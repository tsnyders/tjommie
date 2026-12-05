import { z } from "zod";
import { CommitSha, Project, ProjectCheck, ProjectInput } from "./projects.ts";

// What a project holds beyond its strict Project object, kept apart so older apps never see it: its extra repositories
// (each with its own branches and checks), the accounts its agents may use, whether it was made with the setup steps
// (and so needs one lead), whether its lead may create agents without asking, and a task's repository.
const Id = z.string().min(1).max(128);
const Ref = z.string().min(12).max(200).regex(/^refs\/heads\/[A-Za-z0-9][A-Za-z0-9/._-]*$/);
export const ProjectRepositorySettings = z.strictObject({ repositoryId: Id, baseRef: Ref, targetRef: Ref, checks: z.array(ProjectCheck).max(20) });
export type ProjectRepositorySettings = z.infer<typeof ProjectRepositorySettings>;
const Repositories = z.array(ProjectRepositorySettings).max(9);
const AccountIds = z.array(Id).max(20);
export const ProjectSetup = z.strictObject({ projectId: Id, repositories: Repositories, accountIds: AccountIds, leadRequired: z.boolean(), leadMayCreate: z.boolean() });
export type ProjectSetup = z.infer<typeof ProjectSetup>;
export const ProjectSetupInput = z.strictObject({ projectId: Id, repositories: Repositories, accountIds: AccountIds, leadMayCreate: z.boolean() });
export const GuidedProject = z.strictObject({ input: ProjectInput, repositories: Repositories, accountIds: AccountIds, leadMayCreate: z.boolean() });
export const TaskRepository = z.strictObject({ taskId: Id, repositoryId: Id.nullable() });
export type TaskRepository = z.infer<typeof TaskRepository>;

export const projectSetupMethods = {
  "projects.setup": { params: z.strictObject({ projectId: Id }), result: ProjectSetup },
  "projects.setSetup": { params: ProjectSetupInput, result: ProjectSetup },
  "projects.createGuided": { params: GuidedProject, result: Project },
  "tasks.repository": { params: z.strictObject({ id: Id }), result: TaskRepository },
  "tasks.setRepository": { params: TaskRepository, result: TaskRepository },
  // The project and heads as a task sees them: its repository's, when it works in an extra one.
  "tasks.project": { params: z.strictObject({ id: Id }), result: Project },
  "tasks.heads": { params: z.strictObject({ id: Id }), result: z.strictObject({ baseSha: CommitSha, targetSha: CommitSha }) },
} as const;
