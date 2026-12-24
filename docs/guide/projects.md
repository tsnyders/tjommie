# Projects

A project is a team of agents working on one Git repository (a folder of code with its history). It suits software work. If you do not write software, you can skip this page.

## Make a team

1. Choose **Projects** in the sidebar, then **New project**.
2. Fill in **Project name**.
3. Choose **Repository on this host**, then **Base branch ref** and **Integration target ref**.
4. Under **Agents and roles**, give agents the roles **Lead**, **Developer**, **Reviewer** or **Tester**.
5. If you want automatic checks, fill in **Accepted checks (JSON array)**: up to 20 entries, each with an id, label, command and args.
6. Choose **Save team**.

An agent can be on only one active project.

## Run a task

1. Choose **New task**. Fill in **Title**, **Instructions** and the **Acceptance checklist (one item per line)**.
2. Choose **Save task**. Nothing starts yet.
3. Choose **Start task**. The task works in its own separate copy of the code (a worktree).
4. Choose **Run review** and **Run checks** to test the committed changes.
5. Choose **Integrate accepted commit**, then **Integrate locally**.

**Return to developer** sends a task back. **Stop** and **Cancel task** end it. **Open team room** opens the team's chat.

## What to expect

Integration changes your target branch on your computer only. Sending it to a server, and pull requests, are separate steps you take yourself.

## Limits

- Integration needs a reviewer, a tester and accepted checks.
- **Run review** works only when the reviewer uses a Claude account with an API key (not a subscription, and not a fallback key).
- Project Review is not available on a Mac.
