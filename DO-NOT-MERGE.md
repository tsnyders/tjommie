# ⛔ DO NOT MERGE THIS BRANCH INTO `main`

`clyde/feat-experimental` is Clyde's experimental branch. **Never merge it into `main`**, and never open a pull request
from it into `main`, `dev` or a release branch. If you pulled it, use it for testing only.

## Why

It is built on an early "Mac standalone, GitHub cloning, CoWork and project setup (stage 1)" commit that `main` never
took: `main` has its own Mac support since 0.8.x. Merging it would bring in a second, conflicting Mac implementation
(about 34 files and 1,000 conflicting lines in platform code at the time of writing).

## What is on it

- Project chat: copy buttons, every model, the project brief, the Project pane, New agent, Ask the lead.
- Antigravity and OpenCode providers; agents per account; Import agents and Import from Paseo.
- Many agents: a turn limit with a line, waiting places, an @everyone check, agent descriptions and thinking levels,
  Import all and Remove duplicates.
- Linear per project (read only).
- Live work: who is working on what, where, how far along, tokens, memory and account use.

## Taking something from it

Bring a change to `main` as its own fresh branch from `main`, re-applied and reviewed there — never by merging this one.
