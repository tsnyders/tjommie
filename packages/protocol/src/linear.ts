import { z } from "zod";
import { ApiKey } from "./accounts.ts";

// Linear per project, read only: Linear accounts (a personal API key the daemon keeps) and a project's link to a Linear
// team whose open tickets its agents read. Kept apart from the strict wire objects.
const Id = z.string().min(1).max(200);
const Name = z.string().max(500);
export const LinearAccount = z.strictObject({ id: Id, name: Name, email: Name });
export type LinearAccount = z.infer<typeof LinearAccount>;
export const LinearTeam = z.strictObject({ id: Id, key: Name, name: Name });
export type LinearTeam = z.infer<typeof LinearTeam>;
export const LinearChoice = z.strictObject({ id: Id, name: Name });
export type LinearChoice = z.infer<typeof LinearChoice>;
export const LinearTeamFilters = z.strictObject({ projects: z.array(LinearChoice), labels: z.array(LinearChoice) });
export type LinearTeamFilters = z.infer<typeof LinearTeamFilters>;
export const ProjectLinearLink = z.strictObject({
  accountId: Id,
  teamId: Id,
  projectIds: z.array(Id).max(200),
  labelIds: z.array(Id).max(200),
});
export type ProjectLinearLink = z.infer<typeof ProjectLinearLink>;
export const ProjectLinear = z.strictObject({
  projectId: Id,
  link: ProjectLinearLink,
  teamKey: Name,
  teamName: Name,
  watching: z.number().int().nonnegative(),
  readAt: z.string().nullable(),
  problem: z.string().nullable(),
});
export type ProjectLinear = z.infer<typeof ProjectLinear>;
export const ProjectLinearState = z.strictObject({ linear: ProjectLinear.nullable() });
export type ProjectLinearState = z.infer<typeof ProjectLinearState>;

export const linearMethods = {
  "linear.accounts": { params: z.object({}), result: z.array(LinearAccount) },
  // The key is checked with Linear before it is kept, and never sent back.
  "linear.addAccount": { params: z.strictObject({ key: ApiKey }), result: LinearAccount },
  "linear.removeAccount": { params: z.object({ id: z.string() }), result: z.object({}) },
  "linear.teams": { params: z.strictObject({ accountId: Id }), result: z.array(LinearTeam) },
  "linear.teamFilters": { params: z.strictObject({ accountId: Id, teamId: Id }), result: LinearTeamFilters },
  "projects.linear": { params: z.strictObject({ projectId: Id }), result: ProjectLinearState },
  "projects.setLinear": {
    params: z.strictObject({ projectId: Id, link: ProjectLinearLink.nullable() }),
    result: ProjectLinearState,
  },
} as const;
