import { createRunner, type Environment } from "./runner.ts";

export default {
	async scheduled(_event: unknown, env: Environment): Promise<void> {
		try {
			const outcome = await createRunner(env)();
			if (outcome.status !== "idle") {
				console.log(JSON.stringify(outcome));
			}
		} catch {
			throw new Error("Atom runner poll failed");
		}
	},
};
