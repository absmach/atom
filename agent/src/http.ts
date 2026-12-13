import { type FetchLike, Transport } from "@absmach/atom-sdk";
import { LIMITS, object, RunError } from "./contract.ts";

const runnerPaths = {
	claim: "/v1/agents/runner/claim",
	submit: "/v1/agents/runner/submit",
	fail: "/v1/agents/runner/fail",
} as const;

export const OPENAI_URL = "https://api.openai.com/v1/chat/completions";

export const OPENROUTER_URL = "https://openrouter.ai/api/v1/chat/completions";

export function parseOrigin(
	value: string | undefined,
	allowLoopback: boolean,
): string {
	let url: URL;
	try {
		url = new URL(value ?? "");
	} catch {
		throw new Error("Invalid ATOM_AGENT_ORIGIN");
	}
	const loopback =
		allowLoopback &&
		url.protocol === "http:" &&
		["127.0.0.1", "localhost", "[::1]"].includes(url.hostname);
	if (
		(!loopback && url.protocol !== "https:") ||
		url.href !== `${url.origin}/`
	) {
		throw new Error("Invalid ATOM_AGENT_ORIGIN");
	}
	return url.origin;
}

export async function readJson(
	response: Response,
	maxBytes: number,
): Promise<unknown> {
	const reader = response.body?.getReader();
	if (!reader) {
		throw new RunError("invalid_output");
	}
	const decoder = new TextDecoder("utf-8", { fatal: true });
	let size = 0;
	let content = "";
	try {
		for (;;) {
			const { done, value } = await reader.read();
			if (done) {
				return JSON.parse(content + decoder.decode()) as unknown;
			}
			size += value.byteLength;
			if (size > maxBytes) {
				throw new RunError("invalid_output");
			}
			content += decoder.decode(value, { stream: true });
		}
	} catch {
		// Do not wait for a producer to acknowledge cancellation.
		void reader.cancel().catch(() => {});
		throw new RunError("invalid_output");
	} finally {
		reader.releaseLock();
	}
}

export function discard(response: Response): void {
	void response.body?.cancel().catch(() => {});
}

export function atomClient(origin: string, token: string, fetch: FetchLike) {
	const allowed = new Set(
		Object.values(runnerPaths).map((path) => origin + path),
	);
	const guardedFetch: FetchLike = async (input, init) => {
		if (
			typeof input !== "string" ||
			!allowed.has(input) ||
			init?.method !== "POST"
		) {
			throw new Error("Invalid Atom runner request");
		}
		const response = await fetch(input, {
			...init,
			redirect: "manual",
			credentials: "omit",
		});
		if (response.ok) {
			return response;
		}
		// The SDK normally decodes error bodies. Cap the work and keep upstream content private.
		discard(response);
		return new Response(
			JSON.stringify({ error: "Atom runner request failed" }),
			{ status: response.status },
		);
	};

	return async (
		operation: keyof typeof runnerPaths,
		json: object,
		requestId?: string,
	): Promise<unknown> => {
		const transport = new Transport({
			baseUrl: origin,
			accessToken: token,
			autoRefresh: false,
			fetch: guardedFetch,
			...(requestId === undefined ? {} : { requestIdFactory: () => requestId }),
		});
		const signal = AbortSignal.timeout(5000);
		const response = await transport.requestRestResponse(
			runnerPaths[operation],
			{
				method: "POST",
				json,
				signal,
			},
		);
		const body = object(
			await readJson(
				response,
				operation === "claim" ? LIMITS.claimBytes : 1024,
			),
		);
		if (operation !== "claim" && body.ok !== true) {
			throw new RunError("invalid_output");
		}
		return operation === "claim" ? body.work : body;
	};
}
