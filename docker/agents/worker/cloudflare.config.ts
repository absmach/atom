// Release the prebuilt, tested worker.js bundle with the Cloudflare CLI.
// A plain deploy cannot start processing work. Set the schedule explicitly.
const scheduled = process.env.ATOM_AGENT_ENABLE_CRON === "true";
const run = process.env.ATOM_AGENT_VERIFY_RUN_ID ?? "";
const expiry = process.env.ATOM_AGENT_VERIFY_UNTIL ?? "";
const now = Math.floor(Date.now() / 1000);
if (scheduled && (
  !/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i.test(run) ||
  !/^\d{10}$/.test(expiry) || Number(expiry) <= now || Number(expiry) > now + 1200
)) {
  throw new Error("A scheduled pilot requires one run ID and a deadline within 20 minutes");
}

export default {
  worker: {
    name: "atom-digest-runner",
    entrypoint: "./worker.js",
    compatibilityDate: "2026-08-01",
    workersDev: false,
    previewUrls: false,
    triggers: scheduled
      ? [{ type: "scheduled", schedule: "* * * * *" }]
      : [],
    env: {
      ATOM_AGENT_ORIGIN: { type: "text", value: "https://absmach-atom-agents-api.fly.dev" },
      ATOM_AGENT_PILOT: { type: "text", value: scheduled ? "verify" : "paused" },
      ATOM_AGENT_RUNNER_TOKEN: { type: "secret" },
      ...(scheduled
        ? {
            OPENROUTER_API_KEY: { type: "secret" },
            ATOM_AGENT_VERIFY_RUN_ID: { type: "text", value: run },
            ATOM_AGENT_VERIFY_UNTIL: { type: "text", value: expiry },
          }
        : {}),
      ATOM_AGENT_MODEL: { type: "text", value: "gpt-4o-mini" },
      ATOM_AGENT_PROVIDER: { type: "text", value: "openrouter" },
      ATOM_AGENT_INPUT_MICROS_PER_MILLION: { type: "text", value: "150000" },
      ATOM_AGENT_OUTPUT_MICROS_PER_MILLION: { type: "text", value: "600000" },
      ATOM_AGENT_MAX_COST_MICROS: { type: "text", value: "1536" },
      ATOM_AGENT_MAX_JOBS_PER_TICK: { type: "text", value: "1" },
    },
  },
};
