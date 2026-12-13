// Exercise the deployed entry point against this test's real Rust process.
// Map only the synthetic HTTPS origin to the disposable loopback listener.
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const fromAgent = createRequire(new URL("../agent/package.json", import.meta.url));
const { build } = fromAgent("esbuild");
const { Miniflare } = fromAgent("miniflare");
const local = new URL(process.env.ATOM_AGENT_ORIGIN);
assert.equal(local.hostname, "127.0.0.1");
assert.equal(local.protocol, "http:");
assert.ok(local.port);
const origin = "https://digest.example.test";
const bundle = await build({
  entryPoints: ["src/worker.ts"],
  bundle: true,
  format: "esm",
  platform: "browser",
  write: false,
});
const calls = [];
// A simulated provider response exercises the real adapter without external requests.
const fixture = process.argv[2] === "--model-fixture";
const count = fixture ? Number(process.argv[3]) : 1;
assert.ok(Number.isInteger(count) && count >= 1 && count <= 20);
const worker = new Miniflare({
  modules: [{ type: "ESModule", path: "worker.js", contents: bundle.outputFiles[0].text }],
  compatibilityDate: "2026-08-01",
  unsafeTriggerHandlers: true,
  cf: false,
  bindings: {
    ATOM_AGENT_ORIGIN: origin,
    ATOM_AGENT_RUNNER_TOKEN: process.env.ATOM_AGENT_RUNNER_TOKEN,
    ATOM_AGENT_MODEL: fixture ? "gpt-4o-mini" : "deterministic",
    ...(fixture && {
      OPENAI_API_KEY: "local-fixture",
      ATOM_AGENT_INPUT_MICROS_PER_MILLION: "150000",
      ATOM_AGENT_OUTPUT_MICROS_PER_MILLION: "600000",
    }),
  },
  async outboundService(request) {
    const url = new URL(request.url);
    if (fixture && request.url === "https://api.openai.com/v1/chat/completions") {
      calls.push("provider");
      assert.ok(request.headers.get("authorization") === "Bearer local-fixture");
      const body = await request.json();
      assert.equal(body.model, "gpt-4o-mini");
      assert.equal(body.store, false);
      const input = JSON.parse(body.messages[1].content);
      assert.deepEqual(input.untrusted_passages, [{ id: 0, text: "The grant form is due 15 January." }]);
      const content = JSON.stringify({ answer: "15 January — grant form", evidence_ids: [0] });
      return Response.json({
        choices: [{ finish_reason: "stop", message: { content, refusal: null } }],
        usage: { prompt_tokens: 688, completion_tokens: 22 },
      });
    }
    assert.equal(url.origin, origin);
    assert.match(url.pathname, /^\/v1\/agents\/runner\/(claim|submit|fail)$/);
    assert.equal(request.method, "POST");
    calls.push(url.pathname.split("/").pop());
    const headers = new Headers({ "content-type": "application/json" });
    for (const name of ["authorization", "x-request-id"]) {
      if (request.headers.has(name)) headers.set(name, request.headers.get(name));
    }
    return fetch(new URL(url.pathname, local), {
      method: "POST",
      redirect: "error",
      headers,
      body: await request.text(),
      signal: AbortSignal.timeout(5000),
    });
  },
});
try {
  for (let i = 0; i < count; i++) {
    const result = await worker.dispatchFetch("http://localhost/cdn-cgi/local/scheduled?format=json");
    assert.ok(result.ok);
    assert.deepEqual(calls.splice(0), fixture ? ["claim", "provider", "submit"] : ["claim", "submit"]);
  }
  console.log("Scheduled workerd invocation claimed and submitted through Rust.");
} finally {
  await worker.dispose();
}
