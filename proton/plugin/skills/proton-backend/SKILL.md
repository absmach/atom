---
name: proton-backend
description: Connect a server of your own to Atom - decide which records Atom keeps and which your own database keeps, call Atom as the signed-in person or as a service, ask about access without slowing pages or holding database locks, tell "no answer" from "no", write to two databases, do work of minutes that Atom hands out as jobs ([jobs] with `on`, atom.work), and test against real Atom. Use when an app has its own backend (Node, Python, Go, Elixir, Java...) in front of or beside Atom, when a worker needs a queue, or when moving an existing server's access rules to Atom. Not for an app whose browser calls Atom directly.
---

# Atom behind your own server

The guide comes with the installed program, so that it fits the version you work with. Read it
first, whole, and follow it: call the `guide` tool of the proton MCP server with
`{"name": "backend"}`, or run `atom guide backend`.

Without either, stop and say that Atom Studio has to be installed:
https://github.com/absmach/atom#1-install. Do not go on from memory.
