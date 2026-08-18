use std::time::Duration;

use super::*;
use crate::opportunity::SourceUrl;

fn url() -> SourceUrl {
    SourceUrl::parse("https://www.wemakedevs.org/hackathons/scrape-verse").unwrap()
}

fn collector() -> CollectorId {
    CollectorId::parse("c_mpohus372o5tmid1jk").unwrap()
}

// Typed argv inputs and their persisted spellings.

#[test]
fn collector_ids_match_the_documented_shape() {
    assert!(CollectorId::parse("c_mp3tuab31lswoxvpws").is_ok());
    assert_eq!(
        CollectorId::parse("  c_mp3tuab31lswoxvpws  ")
            .unwrap()
            .as_str(),
        "c_mp3tuab31lswoxvpws"
    );
    // Anything that could become another argument is refused.
    assert!(CollectorId::parse("c_abc; rm -rf /").is_err());
    assert!(CollectorId::parse("--reject").is_err());
    assert!(CollectorId::parse("c_ab").is_err());
    assert!(CollectorId::parse("mp3tuab31lswoxvpws").is_err());
    assert!(CollectorId::parse("c_$(whoami)").is_err());
    assert_eq!(
        CollectorId::parse("  c_$(whoami)  ").unwrap_err(),
        AdapterError::InvalidCollectorId {
            value: "c_$(whoami)".to_owned()
        }
    );
}

#[test]
fn safe_argv_identifiers_offer_standard_text_interfaces() {
    let collector: CollectorId = "c_mp3tuab31lswoxvpws".parse().unwrap();
    let scraper: ScraperName = "source-research.v1".parse().unwrap();

    assert_eq!(collector.to_string(), collector.as_ref());
    assert_eq!(scraper.to_string(), scraper.as_ref());
}

#[test]
fn collector_ids_round_trip_through_owned_json_admission() {
    let collector = CollectorId::parse("c_mp3tuab31lswoxvpws").unwrap();
    let encoded = serde_json::to_string(&collector).unwrap();
    let decoded: CollectorId = serde_json::from_str(&encoded).unwrap();

    assert_eq!(decoded, collector);
    assert_eq!(encoded, r#""c_mp3tuab31lswoxvpws""#);
    assert_eq!(
        serde_json::from_str::<CollectorId>(r#""  c_mp3tuab31lswoxvpws  ""#)
            .unwrap()
            .as_str(),
        collector.as_str()
    );
}

#[test]
fn option_shaped_text_never_becomes_a_bare_positional() {
    assert_eq!(
        BoundedPrompt::description("--name evil").unwrap_err(),
        AdapterError::OptionShaped {
            field: "scraper description"
        }
    );
    assert_eq!(
        BoundedPrompt::heal_prompt("-o /etc/passwd").unwrap_err(),
        AdapterError::OptionShaped {
            field: "heal prompt"
        }
    );
    // Ordinary prose that merely contains a dash is fine.
    assert!(BoundedPrompt::description("recover the prize-type field").is_ok());
}

// Closed operation registry and remote-effect policy.

#[test]
fn every_allowlisted_operation_is_covered_by_the_security_invariants() {
    // The sample list is what the shell/credential/smuggling tests iterate,
    // so an operation missing from it is an operation nobody checked.
    assert_eq!(
        sample_operations().len(),
        operation::OPERATION_KIND_COUNT,
        "an operation was added without extending the security sample"
    );
}

#[test]
fn every_operation_has_an_explicit_policy() {
    let policies = sample_operations()
        .iter()
        .map(|operation| {
            (
                operation.label(),
                operation.timeout_class(),
                operation.mutates_remote_state(),
            )
        })
        .collect::<Vec<_>>();

    assert_eq!(
        policies,
        vec![
            ("discover", TimeoutClass::Collection, false),
            ("version", TimeoutClass::Immediate, false),
            ("scraper.create", TimeoutClass::AiJob, true),
            ("scraper.run", TimeoutClass::Collection, false),
            ("scraper.heal", TimeoutClass::AiJob, true),
            ("scraper.approve", TimeoutClass::AiJob, true),
        ]
    );
}

#[test]
fn approval_decisions_have_one_canonical_proof_label() {
    assert_eq!(ApprovalDecision::Approve.as_str(), "approve");
    assert_eq!(ApprovalDecision::Reject.as_str(), "reject");
}

// Bounded prompts and collector names.

#[test]
fn prompts_are_bounded_to_the_limits_the_cli_documents() {
    assert!(BoundedPrompt::description(&"x".repeat(MAX_DESCRIPTION_CHARS)).is_ok());
    assert!(BoundedPrompt::description(&"x".repeat(MAX_DESCRIPTION_CHARS + 1)).is_err());
    assert!(BoundedPrompt::heal_prompt(&"x".repeat(MAX_HEAL_PROMPT_CHARS)).is_ok());
    assert!(BoundedPrompt::heal_prompt(&"x".repeat(MAX_HEAL_PROMPT_CHARS + 1)).is_err());
    assert!(BoundedPrompt::heal_prompt("   ").is_err());

    let overlong_words = "word ".repeat(200);
    assert_eq!(
        BoundedPrompt::description(&overlong_words).unwrap_err(),
        AdapterError::TooLong {
            field: "scraper description",
            max: MAX_DESCRIPTION_CHARS,
            actual: 999,
        }
    );
    let mut overlong_control = "x".repeat(MAX_DESCRIPTION_CHARS + 1);
    overlong_control.push('\u{1b}');
    assert_eq!(
        BoundedPrompt::description(&overlong_control).unwrap_err(),
        AdapterError::ControlCharacters {
            field: "scraper description"
        }
    );

    let above_every_remote_limit = "x".repeat(MAX_HEAL_PROMPT_CHARS + 1);
    let error =
        BoundedPrompt::new(&above_every_remote_limit, "custom prompt", usize::MAX).unwrap_err();
    assert_eq!(
        error,
        AdapterError::TooLong {
            field: "custom prompt",
            max: MAX_HEAL_PROMPT_CHARS,
            actual: MAX_HEAL_PROMPT_CHARS + 1,
        },
    );
}

#[test]
fn prompts_normalize_newlines_away() {
    let prompt = BoundedPrompt::heal_prompt("recover\nthe   prize\tfield").unwrap();
    assert_eq!(prompt.as_str(), "recover the prize field");
}

#[test]
fn prompts_reuse_canonical_json_and_retain_established_normalization() {
    let canonical: BoundedPrompt = serde_json::from_str(r#""recover the prize field""#).unwrap();
    let normalized: BoundedPrompt =
        serde_json::from_str(r#""recover\nthe   prize\tfield""#).unwrap();

    assert_eq!(canonical.as_str(), "recover the prize field");
    assert_eq!(normalized, canonical);
}

#[test]
fn owned_canonical_heal_prompts_keep_their_buffer() {
    let text = "recover the missing prize field".to_owned();
    let original_buffer = text.as_ptr();
    let prompt = BoundedPrompt::heal_prompt_from_string(text).unwrap();

    assert_eq!(prompt.as_str().as_ptr(), original_buffer);
}

#[test]
fn scraper_names_reject_argument_shaped_text() {
    assert!(ScraperName::parse("sourcemender-opportunities").is_ok());
    assert!(ScraperName::parse("--name").is_err());
    assert!(ScraperName::parse("has space").is_err());
    assert!(ScraperName::parse("").is_err());
}

// Exact argv shapes and approval semantics.

#[test]
fn run_argv_matches_the_documented_command() {
    let operation = ScraperOperation::Run {
        collector_id: collector(),
        url: url(),
        sync: true,
    };
    assert_eq!(
        operation.argv(),
        vec![
            "scraper",
            "run",
            "c_mpohus372o5tmid1jk",
            "https://www.wemakedevs.org/hackathons/scrape-verse",
            "--sync",
            "--timeout",
            "600",
            "--json",
        ]
    );
}

#[test]
fn create_and_discover_argv_match_the_documented_commands() {
    let create = ScraperOperation::Create {
        url: url(),
        description: BoundedPrompt::description("extract hackathons").unwrap(),
        name: ScraperName::parse("sourcemender").unwrap(),
    };
    assert_eq!(
        create.argv(),
        vec![
            "scraper",
            "create",
            "https://www.wemakedevs.org/hackathons/scrape-verse",
            "extract hackathons",
            "--name",
            "sourcemender",
            "--timeout",
            "1200",
            "--json",
        ]
    );

    let discover = ScraperOperation::Discover {
        query: BoundedPrompt::description("ai hardware hackathons").unwrap(),
        intent: BoundedPrompt::description("rank for a solo developer").unwrap(),
        limit: 10,
    };
    assert_eq!(
        discover.argv(),
        vec![
            "discover",
            "ai hardware hackathons",
            "--intent",
            "rank for a solo developer",
            "--num-results",
            "10",
            "--timeout",
            "600",
            "--json",
        ]
    );
}

#[test]
fn discovery_argv_keeps_direct_library_callers_inside_the_review_window() {
    let query = BoundedPrompt::description("ai hardware hackathons").unwrap();
    let intent = BoundedPrompt::description("rank for a solo developer").unwrap();

    for (requested, emitted) in [(0, "1"), (1, "1"), (25, "25"), (26, "25"), (u32::MAX, "25")] {
        let operation = ScraperOperation::Discover {
            query: query.clone(),
            intent: intent.clone(),
            limit: requested,
        };
        let argv = operation.argv();
        let limit_index = argv
            .iter()
            .position(|argument| argument == "--num-results")
            .unwrap();

        assert_eq!(argv.get(limit_index + 1).map(String::as_str), Some(emitted));
    }
}

#[test]
fn asynchronous_collection_omits_only_the_sync_flag() {
    let operation = ScraperOperation::Run {
        collector_id: collector(),
        url: url(),
        sync: false,
    };
    let argv = operation.argv();

    assert!(!argv.contains(&"--sync".to_owned()));
    assert!(argv.ends_with(&[
        "--timeout".to_owned(),
        "600".to_owned(),
        "--json".to_owned(),
    ]));
}

#[test]
fn heal_argv_never_requests_auto_approval() {
    let operation = ScraperOperation::Heal {
        collector_id: collector(),
        prompt: BoundedPrompt::heal_prompt("hardware_prize returns null").unwrap(),
        verify_url: url(),
    };
    let argv = operation.argv();
    assert_eq!(argv[0], "scraper");
    assert_eq!(argv[1], "heal");
    assert_eq!(argv[2], "c_mpohus372o5tmid1jk");
    assert_eq!(argv[3], "hardware_prize returns null");
    assert!(
        !argv.iter().any(|arg| arg == "--auto-approve"),
        "the approval boundary must never be bypassed at the adapter"
    );
    assert!(!argv.iter().any(|arg| arg == "--auto-save"));
}

#[test]
fn approve_and_reject_differ_only_by_the_documented_flag() {
    let approve = ScraperOperation::Approve {
        collector_id: collector(),
        decision: ApprovalDecision::Approve,
        verify_url: url(),
    };
    let reject = ScraperOperation::Approve {
        collector_id: collector(),
        decision: ApprovalDecision::Reject,
        verify_url: url(),
    };
    assert!(!approve.argv().contains(&"--reject".to_owned()));
    assert!(reject.argv().contains(&"--reject".to_owned()));
}

#[test]
fn an_approval_saves_the_template_it_just_authorized() {
    let approve = ScraperOperation::Approve {
        collector_id: collector(),
        decision: ApprovalDecision::Approve,
        verify_url: url(),
    };
    // Without this the heal job completes but the collector keeps its old
    // template, so the "repaired collector runs again" step silently
    // re-collects the broken data.
    assert!(
        approve.argv().contains(&"--auto-save".to_owned()),
        "an approved repair must be written back to the collector"
    );
    // A rejection must leave the collector untouched.
    let reject = ScraperOperation::Approve {
        collector_id: collector(),
        decision: ApprovalDecision::Reject,
        verify_url: url(),
    };
    assert!(!reject.argv().contains(&"--auto-save".to_owned()));
}

#[test]
fn saving_a_repair_never_becomes_approving_one_unseen() {
    for operation in sample_operations() {
        assert!(
            !operation.argv().iter().any(|arg| arg == "--auto-approve"),
            "{} would skip the review step",
            operation.label()
        );
    }
}

#[test]
fn every_data_operation_requests_machine_readable_output() {
    for operation in sample_operations() {
        // `--version` prints a bare version string and is the one operation
        // Rust reads as text rather than parsing as a result envelope.
        if matches!(operation, ScraperOperation::Version) {
            continue;
        }
        assert!(
            operation.argv().contains(&"--json".to_owned()),
            "{} did not request --json",
            operation.label()
        );
    }
}

#[test]
fn no_operation_can_reach_a_shell_or_smuggle_a_credential() {
    for operation in sample_operations() {
        for argument in operation.argv() {
            assert!(
                !matches!(argument.as_str(), "-c" | "sh" | "bash" | "eval"),
                "{} emitted a shell-shaped argument",
                operation.label()
            );
            assert!(
                !argument.contains("--api-key") && !argument.starts_with("-k"),
                "{} put a credential flag in argv",
                operation.label()
            );
        }
    }
    // The credential travels by environment, and only by environment.
    assert!(environment_allowlist().contains(&API_KEY_ENV));
}

#[test]
fn worker_environment_policy_is_closed_and_stable() {
    assert_eq!(
        environment_allowlist(),
        &[
            API_KEY_ENV,
            "PATH",
            "HOME",
            "XDG_CONFIG_HOME",
            "TMPDIR",
            "NPM_CONFIG_CACHE",
            "NO_COLOR",
            "CI",
            "LANG",
            "LC_ALL",
        ]
    );
}

// Binary resolution, time budgets, and effect classification.

#[test]
fn the_npx_fallback_prefixes_the_package_without_a_global_install() {
    let binary = ResolvedBinary::npx("npx");
    let argv = binary.full_argv(&ScraperOperation::Version);
    assert_eq!(binary.program, "npx");
    assert_eq!(argv, vec!["-y", "-p", CLI_PACKAGE, CLI_BINARY, "--version"]);
    assert_eq!(binary.source, BinarySource::Npx);
}

#[test]
fn a_configured_binary_needs_no_prefix() {
    let binary = ResolvedBinary::configured("/opt/brightdata/bin/brightdata");
    assert!(binary.prefix_args.is_empty());
    assert_eq!(
        binary.full_argv(&ScraperOperation::Version),
        vec!["--version"]
    );
}

#[test]
fn binary_resolution_sources_keep_human_and_persisted_labels_explicit() {
    let cases = [
        (
            ResolvedBinary::configured("/opt/brightdata/bin/brightdata"),
            BinarySource::Configured,
            "configured",
            "configured",
        ),
        (
            ResolvedBinary::on_path("brightdata"),
            BinarySource::OnPath,
            "path",
            "on_path",
        ),
        (ResolvedBinary::npx("npx"), BinarySource::Npx, "npx", "npx"),
    ];

    for (binary, source, human_label, persisted_label) in cases {
        assert_eq!(binary.source, source);
        assert_eq!(binary.source.as_str(), human_label);
        assert_eq!(
            serde_json::to_value(binary.source).unwrap(),
            persisted_label
        );
    }
}

#[test]
fn timeout_classes_are_finite_and_outlive_the_cli_poll() {
    let classes = [
        TimeoutClass::Immediate,
        TimeoutClass::Collection,
        TimeoutClass::AiJob,
    ];
    assert_eq!(classes.len(), operation::TIMEOUT_CLASS_COUNT);
    for class in classes {
        assert!(class.duration() > Duration::ZERO);
        assert!(class.duration() <= Duration::from_secs(24 * 60 * 60));
        if let Some(seconds) = class.cli_seconds() {
            assert!(
                Duration::from_secs(seconds) < class.duration(),
                "the CLI must time out before Rust kills the process group"
            );
        }
    }
}

#[test]
fn mutating_operations_are_labelled_as_such() {
    assert!(!ScraperOperation::Version.mutates_remote_state());
    assert!(!ScraperOperation::Run {
        collector_id: collector(),
        url: url(),
        sync: false
    }
    .mutates_remote_state());
    assert!(ScraperOperation::Heal {
        collector_id: collector(),
        prompt: BoundedPrompt::heal_prompt("fix it").unwrap(),
        verify_url: url(),
    }
    .mutates_remote_state());
}

// Credential-safe worker output.

#[test]
fn known_secret_values_are_redacted_exactly() {
    let mut redactor = Redactor::default();
    redactor.add_secret("super-secret-api-key-value");
    let text = "auth failed for super-secret-api-key-value on zone cli_unlocker";
    let redacted = redactor.redact(text);
    assert!(!redacted.contains("super-secret-api-key-value"));
    assert!(redacted.contains(REDACTION_PLACEHOLDER));
    assert!(redacted.contains("cli_unlocker"));
}

#[test]
fn short_values_are_never_registered_as_secrets() {
    let mut redactor = Redactor::default();
    redactor.add_secret("ok");
    assert_eq!(redactor.redact("ok then"), "ok then");
}

#[test]
fn unknown_credential_shapes_are_redacted_too() {
    let redactor = Redactor::default();
    let credential_shape = format!("{}{}", "sk-live", "A".repeat(20));
    let input = format!("token {credential_shape} and Bearer abcdef1234567890");
    let redacted = redactor.redact(&input);
    assert!(!redacted.contains(&credential_shape));
    assert!(!redacted.contains("abcdef1234567890"));
    assert!(redacted.contains("Bearer [redacted]"));
}

#[test]
fn a_secret_shaped_news_slug_is_not_mutilated() {
    let redactor = Redactor::default();
    let news_url = format!(
        "https://example.com/news/{}{}",
        "sk-", "group-and-nvidia-partnership"
    );
    let credential = format!("{}{}", "sk-live", "A".repeat(20));
    let redacted = redactor.redact(&format!("source {news_url}; token {credential}"));

    assert!(redacted.contains(&news_url));
    assert!(!redacted.contains(&credential));
    assert!(redacted.contains(REDACTION_PLACEHOLDER));

    let query_secret = format!(
        "https://example.com/news?token={}{}",
        "sk-live",
        "B".repeat(20)
    );
    let redacted_query = redactor.redact(&query_secret);
    assert!(!redacted_query.contains("sk-live"));
    assert!(redacted_query.contains(REDACTION_PLACEHOLDER));
}

#[test]
fn redaction_leaves_ordinary_text_intact() {
    let redactor = Redactor::default();
    let text = "collector c_mpohus372o5tmid1jk returned 3 records";
    assert_eq!(redactor.redact(text), text);
}

#[test]
fn arbitrary_worker_bytes_are_lossily_decoded_then_redacted() {
    let mut redactor = Redactor::default();
    redactor.add_secret("super-secret-api-key-value");

    let redacted = redactor
        .redact_bytes(b"worker \xff leaked super-secret-api-key-value and Bearer abcdef123456");

    assert!(redacted.contains('\u{fffd}'));
    assert!(!redacted.contains("super-secret-api-key-value"));
    assert!(!redacted.contains("abcdef123456"));
    assert_eq!(redacted.matches(REDACTION_PLACEHOLDER).count(), 2);
}

#[test]
fn incomplete_secret_shapes_remain_readable_prose() {
    let redactor = Redactor::default();

    for text in ["prefix sk-", "Bearer short", "Bearer of good news"] {
        assert_eq!(redactor.redact(text), text);
    }
}

// Heal-response status projection.

#[test]
fn heal_status_recognises_the_documented_approval_gate() {
    for alias in AWAITING_APPROVAL_STATUS_ALIASES {
        assert_eq!(HealStatus::from_wire(alias), HealStatus::AwaitingApproval);
    }
    for alias in DONE_STATUS_ALIASES {
        assert_eq!(HealStatus::from_wire(alias), HealStatus::Done);
    }
    for alias in FAILED_STATUS_ALIASES {
        assert_eq!(HealStatus::from_wire(alias), HealStatus::Failed);
    }
    assert_eq!(HealStatus::from_wire(" DONE "), HealStatus::Done);
    assert_eq!(
        HealStatus::from_wire("  QuEuEd  "),
        HealStatus::Other("queued".to_owned())
    );

    for (status, canonical) in [
        (HealStatus::AwaitingApproval, "awaiting_approval"),
        (HealStatus::Done, "done"),
        (HealStatus::Failed, "failed"),
        (HealStatus::Other("queued".to_owned()), "queued"),
    ] {
        assert_eq!(status.as_str(), canonical);
    }
}

fn sample_operations() -> Vec<ScraperOperation> {
    vec![
        ScraperOperation::Discover {
            query: BoundedPrompt::description("ai hardware hackathons").unwrap(),
            intent: BoundedPrompt::description(crate::default_intent()).unwrap(),
            limit: 10,
        },
        ScraperOperation::Version,
        ScraperOperation::Create {
            url: url(),
            description: BoundedPrompt::description("extract hackathons").unwrap(),
            name: ScraperName::parse("sourcemender").unwrap(),
        },
        ScraperOperation::Run {
            collector_id: collector(),
            url: url(),
            sync: true,
        },
        ScraperOperation::Heal {
            collector_id: collector(),
            prompt: BoundedPrompt::heal_prompt("recover hardware_prize").unwrap(),
            verify_url: url(),
        },
        ScraperOperation::Approve {
            collector_id: collector(),
            decision: ApprovalDecision::Approve,
            verify_url: url(),
        },
    ]
}
