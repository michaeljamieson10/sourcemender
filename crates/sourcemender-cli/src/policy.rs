//! Process-wide admission policy for explicit remote effects.
//!
//! Reading the environment is kept at the outer function; the closed policy
//! decision below remains deterministic and unit-testable.

use std::env;

const REMOTE_EFFECTS_ENV: &str = "SOURCEMENDER_REMOTE_EFFECTS";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RemoteEffect {
    ExplicitRemoteRead,
    ExplicitRemoteMutation,
}

impl RemoteEffect {
    /// Stable operator-facing label; diagnostics must not depend on `Debug`.
    const fn policy_label(self) -> &'static str {
        match self {
            Self::ExplicitRemoteRead => "ExplicitRemoteRead",
            Self::ExplicitRemoteMutation => "ExplicitRemoteMutation",
        }
    }
}

#[derive(Debug)]
pub(super) struct ExternalCliError {
    pub(super) code: &'static str,
    pub(super) message: String,
    pub(super) exit_code: u8,
}

/// Enforce the operator's process-wide remote-effects policy before a live call.
pub(super) fn enforce_remote_policy(effect: RemoteEffect) -> Result<(), ExternalCliError> {
    let policy = env::var(REMOTE_EFFECTS_ENV).unwrap_or_else(|_| "allow".to_owned());
    evaluate_remote_policy(&policy, effect)
}

/// Interpret the already-read policy without coupling its decision to process state.
fn evaluate_remote_policy(policy: &str, effect: RemoteEffect) -> Result<(), ExternalCliError> {
    match policy.trim() {
        "" | "allow" => Ok(()),
        "deny" => Err(ExternalCliError {
            code: "REMOTE_EFFECT_DENIED",
            message: format!(
                "command classified as {}; {REMOTE_EFFECTS_ENV}=deny",
                effect.policy_label()
            ),
            exit_code: 3,
        }),
        other => Err(ExternalCliError {
            code: "REMOTE_EFFECT_POLICY",
            message: format!("{REMOTE_EFFECTS_ENV} must be allow or deny, got {other:?}"),
            exit_code: 2,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allow_and_blank_are_the_only_permissive_policy_spellings() {
        for policy in ["allow", " allow ", "", "  \n"] {
            assert!(evaluate_remote_policy(policy, RemoteEffect::ExplicitRemoteRead).is_ok());
        }
    }

    #[test]
    fn denial_names_every_effect_and_uses_the_policy_exit_code() {
        for (effect, label) in [
            (RemoteEffect::ExplicitRemoteRead, "ExplicitRemoteRead"),
            (
                RemoteEffect::ExplicitRemoteMutation,
                "ExplicitRemoteMutation",
            ),
        ] {
            let error = evaluate_remote_policy(" deny ", effect).unwrap_err();

            assert_eq!(error.code, "REMOTE_EFFECT_DENIED");
            assert_eq!(
                error.message,
                format!("command classified as {label}; SOURCEMENDER_REMOTE_EFFECTS=deny")
            );
            assert_eq!(error.exit_code, 3);
        }
    }

    #[test]
    fn unknown_policy_values_fail_closed_with_a_usage_error() {
        let error =
            evaluate_remote_policy(" freeze ", RemoteEffect::ExplicitRemoteRead).unwrap_err();

        assert_eq!(error.code, "REMOTE_EFFECT_POLICY");
        assert_eq!(
            error.message,
            "SOURCEMENDER_REMOTE_EFFECTS must be allow or deny, got \"freeze\""
        );
        assert_eq!(error.exit_code, 2);
    }
}
