import { createRunner, type Environment } from "./runner.ts";

export default {
	async scheduled(_event: unknown, env: Environment): Promise<void> {
		try {
			// A previously scheduled event may arrive after the timer is removed.
			const pilot = env.ATOM_AGENT_PILOT;
			if (pilot === "paused") return;
			if (
				pilot !== undefined &&
				(pilot !== "verify" ||
					!env.ATOM_AGENT_VERIFY_RUN_ID ||
					!env.ATOM_AGENT_VERIFY_UNTIL)
			) {
				throw new Error("Invalid pilot configuration");
			}
			const limit = env.ATOM_AGENT_MAX_JOBS_PER_TICK ?? "1";
			if (!/^[1-4]$/u.test(limit)) throw new Error("Invalid batch limit");
			const poll = createRunner(env);
			const cutoff = Date.now() + 20_000;
			// Each job gets a fresh lease. Never claim ahead while a provider call runs.
			for (let i = 0; i < Number(limit) && Date.now() < cutoff; i++) {
				const outcome = await poll();
				if (outcome.status === "idle") break;
				console.log(JSON.stringify(outcome));
				if (outcome.status === "failed") break;
			}
		} catch {
			throw new Error("Atom runner poll failed");
		}
	},
};
