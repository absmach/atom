import { setTimeout as sleep } from "node:timers/promises";
import { createRunner, pollInterval } from "./runner.ts";

async function main(): Promise<void> {
	const args = process.argv.slice(2);
	const once = args.length === 1 && args[0] === "--once";
	if (args.length > 0 && !once) {
		console.error("Usage: local.ts [--once]");
		process.exitCode = 1;
		return;
	}

	let run: ReturnType<typeof createRunner>;
	let interval: number;
	try {
		run = createRunner(
			process.env,
			process.env.ATOM_AGENT_ALLOW_INSECURE_LOCALHOST === "true",
		);
		interval = pollInterval(process.env);
	} catch (error) {
		console.error(
			error instanceof Error ? error.message : "Invalid runner configuration",
		);
		process.exitCode = 1;
		return;
	}

	const shutdown = new AbortController();
	const stop = () => shutdown.abort();
	process.once("SIGINT", stop);
	process.once("SIGTERM", stop);
	try {
		while (!shutdown.signal.aborted) {
			try {
				const outcome = await run();
				if (outcome.status !== "idle" || once) {
					console.log(JSON.stringify(outcome));
				}
				if (once && outcome.status === "failed") {
					process.exitCode = 1;
				}
			} catch {
				console.error("Atom runner poll failed");
				if (once) {
					process.exitCode = 1;
				}
			}
			if (once) {
				break;
			}
			await sleep(interval, undefined, { signal: shutdown.signal });
		}
	} catch (error) {
		if (!shutdown.signal.aborted) {
			throw error;
		}
	} finally {
		process.removeListener("SIGINT", stop);
		process.removeListener("SIGTERM", stop);
	}
}

await main();
