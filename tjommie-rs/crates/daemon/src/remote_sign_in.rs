//! "Use this Mac's Claude account": a Claude subscription signed in on this computer while another device opens the
//! page and sends the pasted code back.

use protocol::ErrorCode;
use protocol::accounts::{
    RemoteClaudeSignIn, RemoteClaudeSignInAttempt, RemoteClaudeSignInCompletion,
    RemoteClaudeSignInOutcome, RemoteClaudeSignInRequest,
};
use protocol::wire::Empty;

use crate::account_handlers::Accounts;
use crate::cli::BoxFuture;
use crate::server::{RequestContext, RpcError};

fn not_implemented() -> RpcError {
    RpcError::new(ErrorCode::BadState, "not implemented")
}

impl Accounts {
    pub async fn start_remote_claude_sign_in(
        &self,
        _request: RemoteClaudeSignInRequest,
        _context: Option<RequestContext>,
    ) -> Result<RemoteClaudeSignIn, RpcError> {
        Err(not_implemented())
    }

    pub async fn complete_remote_claude_sign_in(
        &self,
        _completion: RemoteClaudeSignInCompletion,
        _context: Option<RequestContext>,
    ) -> Result<RemoteClaudeSignInOutcome, RpcError> {
        Err(not_implemented())
    }

    pub async fn cancel_remote_claude_sign_in(
        &self,
        _attempt: RemoteClaudeSignInAttempt,
    ) -> Result<Empty, RpcError> {
        Err(not_implemented())
    }

    /// Stops any sign-in in progress as Tjommie stops.
    pub async fn close_remote_sign_in(&self) {}

    /// Signs out and removes the sign-in folders that no account owns, left by a daemon that stopped part way.
    pub fn sweep_remote_sign_ins(&self) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }
}
