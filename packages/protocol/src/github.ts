import { z } from "zod";
import { ProjectRepository } from "./projects.ts";

// GitHub accounts for projects: sign in with GitHub's own CLI, list an account's repositories, and clone one onto the
// host, where it becomes a project repository. The logins only list and clone; agents never get them.
export const GithubLogin = z.string().regex(/^[A-Za-z0-9][A-Za-z0-9-]{0,38}$/);
export const GithubRepoName = z.string().regex(/^[A-Za-z0-9_.-]{1,100}\/[A-Za-z0-9_.-]{1,100}$/);
export const GithubAccount = z.strictObject({ login: GithubLogin });
export type GithubAccount = z.infer<typeof GithubAccount>;
const AttemptId = z.string().regex(/^[a-f0-9]{32}$/);
export const GithubSignIn = z.strictObject({ id: AttemptId, code: z.string().regex(/^[A-Z0-9]{4}-[A-Z0-9]{4}$/), url: z.string().url().max(200) });
export type GithubSignIn = z.infer<typeof GithubSignIn>;
export const GithubSignInStatus = z.strictObject({ state: z.enum(["pending", "done", "failed"]), login: GithubLogin.nullable(), message: z.string().max(500).nullable() });
export type GithubSignInStatus = z.infer<typeof GithubSignInStatus>;
export const GithubRepo = z.strictObject({ fullName: GithubRepoName, private: z.boolean(), description: z.string().max(400).nullable(), updatedAt: z.string().max(40) });
export type GithubRepo = z.infer<typeof GithubRepo>;

const Empty = z.strictObject({});
export const githubMethods = {
  "github.accounts": { params: Empty, result: z.array(GithubAccount).max(100) },
  "github.signIn": { params: Empty, result: GithubSignIn },
  "github.signInStatus": { params: z.strictObject({ id: AttemptId }), result: GithubSignInStatus },
  "github.repos": { params: z.strictObject({ login: GithubLogin }), result: z.array(GithubRepo).max(1000) },
  "github.clone": { params: z.strictObject({ login: GithubLogin, repo: GithubRepoName }), result: ProjectRepository },
} as const;
