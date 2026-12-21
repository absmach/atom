// Proton's tools for one run of Pi, which has no option that names an MCP
// server: `pi -e <this file>`, with PROTON_BIN and PROTON_PROJECT set.
export default function (pi: {
  registerMcpServer(name: string, config: object): void;
}) {
  const { PROTON_BIN, PROTON_PROJECT } = process.env;
  if (!PROTON_BIN || !PROTON_PROJECT) return;
  pi.registerMcpServer("proton", {
    command: PROTON_BIN,
    args: ["mcp", PROTON_PROJECT],
    description: "The app's model, access rules, tests and database",
  });
}
