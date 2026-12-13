export const LIMITS = {
	files: 4,
	fileBytes: 65_536,
	chunks: 6,
	chunkBytes: 800,
	purposeBytes: 512,
	preferenceBytes: 256,
	inputTokens: 8192,
	outputTokens: 512,
	answerBytes: 2048,
	claimBytes: 48 * 1024,
	providerBytes: 16 * 1024,
} as const;

export type Model = "gpt-4o-mini" | "deterministic";
export type FailureReason =
	| "rate_limited"
	| "timeout"
	| "invalid_output"
	| "budget"
	| "provider";

export type Lease = { run_id: string; fence: number };
export type Citation = {
	source_id: string;
	revision: number;
	start: number;
	end: number;
};
type Chunk = Citation & { sha256: string; text: string };

export type Work = Lease & {
	request_id: string;
	purpose: string;
	preference: string;
	chunks: Chunk[];
	model: Model;
	max_input_tokens: number;
	max_output_tokens: number;
};

export type Draft = {
	answer: string;
	citations: Citation[];
	input_tokens: number;
	output_tokens: number;
};

export class RunError extends Error {
	readonly reason: FailureReason;

	constructor(reason: FailureReason) {
		super(reason);
		this.reason = reason;
	}
}

export function object(value: unknown): Record<string, unknown> {
	if (value === null || typeof value !== "object" || Array.isArray(value)) {
		throw new RunError("invalid_output");
	}
	return value as Record<string, unknown>;
}

const encoder = new TextEncoder();
const uuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;
const sha256 = /^[0-9a-f]{64}$/i;
const requestId = /^[a-z0-9_.-]{1,128}$/i;
const surrogate = /\p{Surrogate}/u;

export function bytes(value: string): number {
	return encoder.encode(value).byteLength;
}

export function boundedText(value: unknown, max: number): value is string {
	return (
		typeof value === "string" && !surrogate.test(value) && bytes(value) <= max
	);
}

export function integer(
	value: unknown,
	min: number,
	max: number,
): value is number {
	return (
		typeof value === "number" &&
		Number.isSafeInteger(value) &&
		value >= min &&
		value <= max
	);
}

export function parseLease(value: unknown): Lease {
	const { run_id, fence } = object(value);
	if (
		typeof run_id !== "string" ||
		!uuid.test(run_id) ||
		!integer(fence, 1, Number.MAX_SAFE_INTEGER)
	) {
		throw new RunError("invalid_output");
	}
	return { run_id, fence };
}

function parseChunk(value: unknown): Chunk {
	const { source_id, sha256: hash, start, end, revision, text } = object(value);
	if (
		typeof source_id !== "string" ||
		!uuid.test(source_id) ||
		typeof hash !== "string" ||
		!sha256.test(hash) ||
		!integer(start, 0, LIMITS.fileBytes - 1) ||
		!integer(end, start + 1, LIMITS.fileBytes) ||
		!integer(revision, 0, Number.MAX_SAFE_INTEGER) ||
		!boundedText(text, LIMITS.chunkBytes) ||
		bytes(text) !== end - start
	) {
		throw new RunError("invalid_output");
	}
	return { source_id, sha256: hash, start, end, revision, text };
}

export function parseWork(value: unknown, lease: Lease): Work {
	const {
		request_id,
		purpose,
		preference,
		chunks,
		model,
		max_input_tokens,
		max_output_tokens,
	} = object(value);
	if (
		typeof request_id !== "string" ||
		!requestId.test(request_id) ||
		!boundedText(purpose, LIMITS.purposeBytes) ||
		purpose.trim().length === 0 ||
		!boundedText(preference, LIMITS.preferenceBytes) ||
		!Array.isArray(chunks) ||
		chunks.length > LIMITS.chunks ||
		(model !== "deterministic" && model !== "gpt-4o-mini") ||
		!integer(max_input_tokens, 1, LIMITS.inputTokens) ||
		!integer(max_output_tokens, 1, LIMITS.outputTokens)
	) {
		throw new RunError("invalid_output");
	}
	const passages = chunks.map(parseChunk);
	const keys = new Set(
		passages.map(
			({ source_id, revision, start, end }) =>
				`${source_id}:${revision}:${start}:${end}`,
		),
	);
	if (
		keys.size !== passages.length ||
		new Set(passages.map(({ source_id }) => source_id)).size > LIMITS.files
	) {
		throw new RunError("invalid_output");
	}
	return {
		...lease,
		request_id,
		purpose,
		preference,
		chunks: passages,
		model,
		max_input_tokens,
		max_output_tokens,
	};
}
