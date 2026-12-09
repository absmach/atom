import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { AtomClient, AtomError } from "../sdk/ts/dist/index.js";

const [, , phase, baseUrl, stateFile] = process.argv;

if (!phase || !baseUrl || !stateFile) {
  console.error(
    "Usage: node scripts/qualify-sqlite-fly-sdk.mjs <phase1|phase2|verify-restored|verify-autostart> <baseUrl> <stateFile>",
  );
  process.exit(1);
}

function sha256Hex(bytes) {
  return crypto.createHash("sha256").update(bytes).digest("hex");
}

function readState() {
  return JSON.parse(fs.readFileSync(stateFile, "utf8"));
}

function writeState(data) {
  fs.mkdirSync(path.dirname(stateFile), { recursive: true });
  fs.writeFileSync(stateFile, JSON.stringify(data, null, 2));
}

async function runPhase1() {
  const email = `qual-${crypto.randomUUID()}@example.test`;
  const password = "Qual-User-Password-42!";
  const tenantId = process.env.ATOM_QUAL_TENANT_ID || null;
  const adminSecret = process.env.ATOM_QUAL_ADMIN_SECRET || "";

  const client = new AtomClient({ baseUrl });
  const signup = await client.auth.signup({
    name: "Fly Qual User",
    email,
    password,
  });
  assert.ok(signup.entityId, "signup must return entityId");

  const adminClient = new AtomClient({ baseUrl });
  if (adminSecret) {
    await adminClient.auth.login({
      identifier: "00000000-0000-0000-0000-000000000001",
      secret: adminSecret,
    });
    if (tenantId) {
      await adminClient.transport.graphql({
        query:
          "mutation AddMember($tid: ID!, $eid: ID!) { addTenantMember(tenantId: $tid, entityId: $eid) }",
        variables: { tid: tenantId, eid: signup.entityId },
      });
    }
  }

  const login = await client.auth.login({
    identifier: email,
    secret: password,
  });
  assert.ok(login.accessToken, "login must return accessToken");
  assert.ok(login.refreshToken, "login must return refreshToken");

  // Single-flight concurrent refresh safety: all 4 concurrent refreshes must
  // resolve cleanly without triggering refresh-token reuse revocation.
  const refreshes = await Promise.all([
    client.auth.refresh(),
    client.auth.refresh(),
    client.auth.refresh(),
    client.auth.refresh(),
  ]);
  const rotatedTokens = new Set(refreshes.map((r) => r.refreshToken));
  assert.equal(rotatedTokens.size, 1, "concurrent refresh must single-flight");
  const currentRefreshToken = refreshes[0].refreshToken;
  assert.ok(currentRefreshToken);

  if (tenantId) {
    client.auth.setActiveWorkspace(tenantId);
  }

  const tasks = client.collection("tasks", tenantId ? { tenantId } : {});
  const created = await tasks.create({
    name: `task-${crypto.randomUUID().slice(0, 8)}`,
    attributes: {
      title: "Initialize SQLite Fly qualification",
      done: false,
      estimate: 3,
    },
  });
  assert.equal(created.revision, 1);

  const listed = await tasks.list({
    attributesIn: { done: [false] },
    orderAttribute: "estimate",
    orderAttributeType: "NUMBER",
    dir: "asc",
    limit: 10,
  });
  assert.ok(listed.items.some((item) => item.id === created.id));

  const fetched = await tasks.get(created.id);
  assert.equal(fetched.id, created.id);

  // `updateResource` enforces manage at object/tenant scope, exercised via adminClient;
  // owner-scoped member writes are exercised via `commitObjectChanges` batch below.
  const adminTasks = adminClient.collection(
    "tasks",
    tenantId ? { tenantId } : {},
  );
  const updated = await adminTasks.update(created.id, {
    attributes: {
      title: "Initialize SQLite Fly qualification",
      done: false,
      estimate: 5,
    },
  });
  assert.equal(updated.revision, 2);

  // Batch commit with expectedRevision + idempotency replay + REVISION_CONFLICT.
  const requestId = crypto.randomUUID();
  const committed = await tasks.batch(
    [
      {
        operation: "update",
        id: created.id,
        expectedRevision: 2,
        attributes: {
          title: "Committed via batch",
          done: true,
          estimate: 5,
        },
      },
    ],
    { requestId },
  );
  assert.equal(committed.objects[0].revision, 3);

  const replayed = await tasks.batch(
    [
      {
        operation: "update",
        id: created.id,
        expectedRevision: 2,
        attributes: {
          title: "Committed via batch",
          done: true,
          estimate: 5,
        },
      },
    ],
    { requestId },
  );
  assert.deepEqual(replayed, committed);

  await assert.rejects(
    () =>
      tasks.batch([
        {
          operation: "update",
          id: created.id,
          expectedRevision: 1,
          attributes: { title: "Stale write", done: true, estimate: 1 },
        },
      ]),
    (err) => err instanceof AtomError && err.code === "REVISION_CONFLICT",
  );

  // File upload + metadata + signed URL + download.
  const payload = Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    Buffer.from("atom-fly-sqlite-sdk-qualification-blob"),
  ]);
  const expectedSha256 = sha256Hex(payload);
  const uploaded = await adminClient.files.upload(payload, {
    tenantId: tenantId || undefined,
    name: "qualification-note.png",
    contentType: "image/png",
  });
  assert.equal(uploaded.sha256, expectedSha256);

  const meta = await adminClient.files.getMetadata(uploaded.id);
  assert.equal(meta.file?.sha256, expectedSha256);

  const signed = await adminClient.files.createSignedUrl(uploaded.id, 300);
  const parsedSigned = new URL(signed.url);
  const expires = Number(parsedSigned.searchParams.get("expires"));
  const signature = parsedSigned.searchParams.get("signature");
  assert.ok(Number.isFinite(expires) && signature);

  const downloaded = await client.files.download(uploaded.id, {
    expires,
    signature,
  });
  const bytes = await downloaded.bytes();
  assert.equal(sha256Hex(bytes), expectedSha256);

  writeState({
    email,
    password,
    tenantId,
    resourceId: created.id,
    fileId: uploaded.id,
    fileSha256: expectedSha256,
    expires,
    signature,
    refreshToken: currentRefreshToken,
  });
  console.log("phase1 ok");
}

async function runPhase2() {
  const state = readState();
  const client = new AtomClient({ baseUrl });
  await client.auth.login({
    identifier: state.email,
    secret: state.password,
  });
  if (state.tenantId) {
    client.auth.setActiveWorkspace(state.tenantId);
  }
  const tasks = client.collection(
    "tasks",
    state.tenantId ? { tenantId: state.tenantId } : {},
  );

  // Old resource remains readable after compatible AppSpec regeneration.
  const existing = await tasks.get(state.resourceId);
  assert.equal(existing.revision, 3);

  // New schema property (`priority`) accepted after regeneration.
  const createdV2 = await tasks.create({
    name: `task-v2-${crypto.randomUUID().slice(0, 8)}`,
    attributes: {
      title: "Post-regeneration task",
      done: false,
      estimate: 8,
      priority: "high",
    },
  });
  assert.equal(createdV2.revision, 1);

  state.resourceV2Id = createdV2.id;
  writeState(state);
  console.log("phase2 ok");
}

async function verifyInstance(mode) {
  const state = readState();
  const client = new AtomClient({ baseUrl });

  // Exchange preserved refresh token directly without prior login on this instance.
  const rotated = await client.auth.refresh(state.refreshToken);
  assert.ok(rotated.accessToken);
  assert.notEqual(rotated.refreshToken, state.refreshToken);

  if (state.tenantId) {
    client.auth.setActiveWorkspace(state.tenantId);
  }
  const tasks = client.collection(
    "tasks",
    state.tenantId ? { tenantId: state.tenantId } : {},
  );
  const existing = await tasks.get(state.resourceId);
  assert.equal(existing.revision, 3);
  if (state.resourceV2Id) {
    const v2 = await tasks.get(state.resourceV2Id);
    assert.equal(v2.attributes.priority, "high");
  }

  const downloaded = await client.files.download(state.fileId, {
    expires: state.expires,
    signature: state.signature,
  });
  const bytes = await downloaded.bytes();
  assert.equal(sha256Hex(bytes), state.fileSha256);

  console.log(`${mode} ok`);
}

if (phase === "phase1") {
  await runPhase1();
} else if (phase === "phase2") {
  await runPhase2();
} else if (phase === "verify-restored" || phase === "verify-autostart") {
  await verifyInstance(phase);
} else {
  console.error(`Unknown phase: ${phase}`);
  process.exit(1);
}
