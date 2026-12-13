import { notFound } from "next/navigation";

export default function AgentsLayout({
  children,
}: {
  children: React.ReactNode;
}) {
  if (process.env.ATOM_AGENTS_ENABLED !== "true") notFound();
  return children;
}
