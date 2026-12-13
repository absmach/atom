import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createServer } from "node:http";
import { test } from "node:test";
import { promisify } from "node:util";

const execute = promisify(execFile);

test("the Node CLI claims and submits a cited draft using loopback HTTP", async (t) => {
	const evidence = "Submit the grant form by 15 January.";
	const citation = {
		source_id: "00000000-0000-0000-0000-000000000075",
		revision: 1,
		start: 0,
		end: Buffer.byteLength(evidence),
	};
	const lease = { run_id: "00000000-0000-0000-0000-000000000025", fence: 1 };
	const work = {
		...lease,
		request_id: "cli-fixture",
		purpose: "List deadlines",
		preference: "Use short dates",
		model: "deterministic",
		max_input_tokens: 8192,
		max_output_tokens: 512,
		chunks: [{ ...citation, text: evidence, sha256: "01".repeat(32) }],
	};
	const requests = [];
	const server = createServer(async (request, response) => {
		let text = "";
		for await (const data of request) {
			text += data;
		}
		requests.push({
			path: request.url,
			headers: request.headers,
			body: JSON.parse(text),
		});
		response.setHeader("content-type", "application/json");
		response.end(
			JSON.stringify(request.url.endsWith("/claim") ? { work } : { ok: true }),
		);
	});
	t.after(() => {
		server.closeAllConnections();
		server.close();
	});
	await new Promise((resolve, reject) => {
		server.once("error", reject);
		server.listen(0, "127.0.0.1", resolve);
	});

	const { stdout } = await execute(
		process.execPath,
		["--experimental-strip-types", "src/local.ts", "--once"],
		{
			env: {
				...process.env,
				ATOM_AGENT_ORIGIN: `http://127.0.0.1:${server.address().port}`,
				ATOM_AGENT_ALLOW_INSECURE_LOCALHOST: "true",
				ATOM_AGENT_MODEL: "deterministic",
				ATOM_AGENT_RUNNER_TOKEN: "fixture-token",
			},
			timeout: 10_000,
		},
	);

	assert.deepEqual(JSON.parse(stdout), {
		status: "submitted",
		request_id: work.request_id,
	});
	assert.deepEqual(
		requests.map(({ path }) => path),
		["/v1/agents/runner/claim", "/v1/agents/runner/submit"],
	);
	assert.ok(
		requests.every(
			({ headers }) => headers.authorization === "Bearer fixture-token",
		),
	);
	assert.equal(requests[1].headers["x-request-id"], work.request_id);
	assert.deepEqual(requests[1].body.citations, [citation]);
	assert.ok(requests[1].body.answer.includes(evidence));
	assert.ok(requests[1].body.answer.includes(work.preference));
});
