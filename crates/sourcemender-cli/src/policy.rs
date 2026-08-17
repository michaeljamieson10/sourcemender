use std::env;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoteEffect {
    ExplicitRemoteRead,
    ExplicitRemoteMutation,
}

#[derive(Debug)]
pub struct ExternalCliError {
    pub code: &'static str,
    pub message: String,
    pub exit_code: u8,
}

/// Enforce the operator's process-wide remote-effects policy before a live call.
pub fn enforce_remote_policy(effect: RemoteEffect) -> Result<(), ExternalCliError> {
    let policy = env::var("SOURCEMENDER_REMOTE_EFFECTS").unwrap_or_else(|_| "allow".to_owned());
    match policy.trim() {
        "" | "allow" => Ok(()),
        "deny" => Err(ExternalCliError {
            code: "REMOTE_EFFECT_DENIED",
            message: format!("command classified as {effect:?}; SOURCEMENDER_REMOTE_EFFECTS=deny"),
            exit_code: 3,
        }),
        other => Err(ExternalCliError {
            code: "REMOTE_EFFECT_POLICY",
            message: format!("SOURCEMENDER_REMOTE_EFFECTS must be allow or deny, got {other:?}"),
            exit_code: 2,
        }),
    }
}
