import type { FetchLike } from "@absmach/atom-sdk";
import {
	type FailureReason,
	parseLease,
	parseWork,
	RunError,
	type Work,
} from "./contract.ts";
import { atomClient, parseOrigin } from "./http.ts";
import { deterministic, openAI, type Tariff } from "./provider.ts";

export type Environment = Readonly<Record<string, string | undefined>>;

function requiredSecret(value: string | undefined, name: string): string {
	if (!value || value.length > 4096 || !/^[!-~]+$/u.test(value)) {
		throw new Error(`Invalid ${name}`);
	}
	return value;
}

function configuredInteger(
	value: string | undefined,
	name: string,
	min: number,
): number {
	const parsed = Number(value);
	if (
		!value ||
		!/^\d+$/u.test(value) ||
		!Number.isSafeInteger(parsed) ||
		parsed < min
	) {
		throw new Error(`Invalid ${name}`);
	}
	return parsed;
}

export function pollInterval(env: Environment): number {
	const parsed = configuredInteger(
		env.ATOM_AGENT_POLL_INTERVAL_MS ?? "1000",
		"ATOM_AGENT_POLL_INTERVAL_MS",
		1000,
	);
	if (parsed > 60_000) {
		throw new Error("Invalid ATOM_AGENT_POLL_INTERVAL_MS");
	}
	return parsed;
}

export type Outcome =
	| { status: "idle" }
	| { status: "submitted"; request_id: string }
	| { status: "failed"; request_id?: string; reason: FailureReason };

export function createRunner(
	env: Environment,
	allowLoopback = false,
	fetch: FetchLike = (input, init) => globalThis.fetch(input, init),
) {
	const origin = parseOrigin(env.ATOM_AGENT_ORIGIN, allowLoopback);
	const token = requiredSecret(
		env.ATOM_AGENT_RUNNER_TOKEN,
		"ATOM_AGENT_RUNNER_TOKEN",
	);
	const atom = atomClient(origin, token, fetch);

	const model = env.ATOM_AGENT_MODEL ?? "deterministic";
	let generate: (
		work: Work,
	) => ReturnType<typeof deterministic> | ReturnType<typeof openAI>;
	if (model === "gpt-4o-mini") {
		const key = requiredSecret(env.OPENAI_API_KEY, "OPENAI_API_KEY");
		const tariff: Tariff = {
			input: configuredInteger(
				env.ATOM_AGENT_INPUT_MICROS_PER_MILLION,
				"ATOM_AGENT_INPUT_MICROS_PER_MILLION",
				1,
			),
			output: configuredInteger(
				env.ATOM_AGENT_OUTPUT_MICROS_PER_MILLION,
				"ATOM_AGENT_OUTPUT_MICROS_PER_MILLION",
				1,
			),
			max: configuredInteger(
				env.ATOM_AGENT_MAX_COST_MICROS ?? "1536",
				"ATOM_AGENT_MAX_COST_MICROS",
				1,
			),
		};
		generate = (work) => openAI(work, key, tariff, fetch);
	} else if (model === "deterministic") {
		generate = deterministic;
	} else {
		throw new Error("Invalid ATOM_AGENT_MODEL");
	}

	return async (): Promise<Outcome> => {
		const value = await atom("claim", {});
		if (value === null) {
			return { status: "idle" };
		}
		const lease = parseLease(value);
		let work: Work | undefined;
		let result: Awaited<ReturnType<typeof generate>>;
		try {
			work = parseWork(value, lease);
			if (work.model !== model) {
				throw new RunError("provider");
			}
			result = await generate(work);
		} catch (error) {
			const reason = error instanceof RunError ? error.reason : "provider";
			await atom("fail", { ...lease, reason }, work?.request_id);
			return {
				status: "failed",
				...(work === undefined ? {} : { request_id: work.request_id }),
				reason,
			};
		}
		// A failed or timed-out submit may have committed. Let the origin recover
		// it from the fenced state without issuing a second mutation.
		await atom("submit", { ...lease, ...result }, work.request_id);
		return {
			status: "submitted",
			request_id: work.request_id,
		};
	};
}
