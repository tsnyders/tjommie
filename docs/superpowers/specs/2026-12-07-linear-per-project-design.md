# Linear per project (read only) — design

Approved in chat on 2026-12-07 ("do read only for now", "okay then build it").

## Why

Every agent in a project should see the project's Linear tickets without each agent (or its CLI) being linked to Linear
itself. Read only for now; commenting or changing tickets may come later.

## Goals

1. Linear accounts in Settings → Accounts: add one with a personal API key (checked against Linear before it is kept), list
   them (name, email), remove one. The key lives in Keychain / Credential Manager and never reaches an agent, a log or the wire
   after it is sent once to be stored.
2. A project's Setup card has a Linear row: pick a Linear account, then a team, optionally narrow to Linear projects and/or
   labels; or disconnect. It says how many open tickets it watches and when it last read them (or why it couldn't).
3. Watched tickets = the team's issues not completed or cancelled, matching the chosen projects (any) and labels (any), newest
   update first. The daemon reads them every 5 minutes and right after the link changes; agents never wait on Linear.
4. Every agent in the project:
   - sees up to 20 watched tickets (identifier, status, title, assignee) in the project brief on its chat turns;
   - has two read-only Tjommie tools: `linear_tickets` (the watched list, all of it) and `linear_ticket` (one ticket in full:
     description, status, assignee, labels, URL and its comments), limited to the project's team.

## Non-goals

No writing to Linear (no comments, status changes or new tickets). No OAuth (personal API key only). No per-agent Linear
links. No per-project agent limits by family and no project prompt (separate designs).

## Constraints

Strict wire: new methods and side tables only. Never `any`. CHANGELOG line per visible change. Network calls only from the
daemon, to `https://api.linear.app/graphql`; tests never touch the network (a trait the tests fake). One test suite at a time.

## Approaches considered

- Daemon reads Linear and caches (chosen): agents need no Linear setup, the key stays with the daemon, briefs stay fast.
- Give agents a Linear MCP server with the key: simplest, but hands every agent the key and write access.
- Agents read Linear through their own CLI links: what the person explicitly doesn't want.

## Left to the builder

Table and method names, the GraphQL query text, how the cache is held, the exact Setup card layout.
