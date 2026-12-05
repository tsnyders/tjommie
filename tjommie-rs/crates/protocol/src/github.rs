//! `github.ts`: GitHub accounts for projects. Sign in with GitHub's own CLI, list an account's repositories, and clone
//! one onto the host as a project repository. The logins only list and clone; agents never get them.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubAccount {
    pub login: String,
}

/// A sign-in that is waiting for the owner: the code to enter at `url`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubSignIn {
    pub id: String,
    pub code: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GithubSignInState {
    Pending,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubSignInStatus {
    pub state: GithubSignInState,
    pub login: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubRepo {
    pub full_name: String,
    pub private: bool,
    pub description: Option<String>,
    pub updated_at: String,
}

/// `github.repos` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubLogin {
    pub login: String,
}

/// `github.clone` params: `repo` is `owner/name`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubClone {
    pub login: String,
    pub repo: String,
}
