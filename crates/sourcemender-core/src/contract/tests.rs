use super::*;

#[test]
fn unknown_contract_ids_fail_closed() {
    for contract in ExtractionContract::catalog() {
        assert_eq!(
            ExtractionContract::by_id(&contract.contract_id),
            Some(contract)
        );
    }
    assert!(ExtractionContract::by_id("whatever-i-typed").is_none());
}

#[test]
fn the_catalog_has_one_unique_row_per_stable_profile() {
    let contracts = ExtractionContract::catalog();
    assert_eq!(
        contracts,
        [
            ExtractionContract::baseline(),
            ExtractionContract::hardware_grade(),
        ]
    );
    assert_eq!(
        contracts
            .iter()
            .map(|contract| contract.contract_id.as_str())
            .collect::<Vec<_>>(),
        [BASELINE_SPEC.contract_id, HARDWARE_GRADE_SPEC.contract_id]
    );
    for (index, contract) in contracts.iter().enumerate() {
        assert!(
            contracts[..index]
                .iter()
                .all(|earlier| earlier.contract_id != contract.contract_id),
            "duplicate contract id: {}",
            contract.contract_id
        );
    }
}

#[test]
fn every_compiled_profile_passes_the_persisted_admission_boundary() {
    for contract in ExtractionContract::catalog() {
        let encoded = serde_json::to_vec(&contract).unwrap();
        let replayed: ExtractionContract = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(replayed, contract);
    }
}

#[test]
fn persisted_contracts_use_the_shared_bounded_identity_rule() {
    let baseline = serde_json::to_value(ExtractionContract::baseline()).unwrap();

    let mut blank = baseline.clone();
    blank["contract_id"] = serde_json::json!("   ");
    assert!(serde_json::from_value::<ExtractionContract>(blank).is_err());

    let mut oversized = baseline.clone();
    oversized["contract_id"] = serde_json::json!("x".repeat(129));
    assert!(serde_json::from_value::<ExtractionContract>(oversized).is_err());

    let mut oversized_label = baseline.clone();
    oversized_label["label"] = serde_json::json!("x".repeat(201));
    assert!(serde_json::from_value::<ExtractionContract>(oversized_label).is_err());

    let mut duplicate_field = baseline.clone();
    let field = duplicate_field["required_fields"][0].clone();
    duplicate_field["required_fields"]
        .as_array_mut()
        .unwrap()
        .push(field);
    assert!(serde_json::from_value::<ExtractionContract>(duplicate_field).is_err());

    let all_fields = FieldName::all()
        .iter()
        .map(|field| serde_json::json!(field.as_str()))
        .collect::<Vec<_>>();
    let mut at_field_limit = baseline.clone();
    at_field_limit["required_fields"] = serde_json::Value::Array(all_fields.clone());
    assert!(serde_json::from_value::<ExtractionContract>(at_field_limit).is_ok());

    let mut over_field_limit = baseline.clone();
    let mut repeated_registry = all_fields;
    repeated_registry.push(serde_json::json!(FieldName::Title.as_str()));
    over_field_limit["required_fields"] = serde_json::Value::Array(repeated_registry);
    let error = serde_json::from_value::<ExtractionContract>(over_field_limit).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("contract has too many required fields"),
        "unexpected error: {error}"
    );

    let mut no_fields = baseline.clone();
    no_fields["required_fields"] = serde_json::json!([]);
    assert!(serde_json::from_value::<ExtractionContract>(no_fields).is_err());

    let mut zero_minimum = baseline.clone();
    zero_minimum["min_records"] = serde_json::json!(0);
    assert!(serde_json::from_value::<ExtractionContract>(zero_minimum).is_err());

    let mut inverted_range = baseline.clone();
    inverted_range["min_records"] = serde_json::json!(2);
    inverted_range["max_records"] = serde_json::json!(1);
    assert!(serde_json::from_value::<ExtractionContract>(inverted_range).is_err());

    let mut excessive_maximum = baseline.clone();
    excessive_maximum["max_records"] = serde_json::json!(MAX_CONTRACT_RECORDS + 1);
    assert!(serde_json::from_value::<ExtractionContract>(excessive_maximum).is_err());

    let mut zero_freshness_window = baseline.clone();
    zero_freshness_window["max_extraction_age_seconds"] = serde_json::json!(0);
    assert!(serde_json::from_value::<ExtractionContract>(zero_freshness_window).is_err());

    let mut unknown_member = baseline;
    unknown_member["future_policy"] = serde_json::json!(true);
    assert!(serde_json::from_value::<ExtractionContract>(unknown_member).is_err());
}

#[test]
fn every_shipped_contract_produces_a_brief_bright_data_will_accept() {
    for contract in ExtractionContract::catalog() {
        let brief = contract.collector_brief();
        // The default contract used to build a 630-character brief, which
        // the adapter refused before any call could be made — `source
        // create` was unusable unless you configured a smaller contract
        // first.
        assert!(
            brief.chars().count() <= crate::brightdata::MAX_DESCRIPTION_CHARS,
            "{} builds a {}-character brief; the limit is {}",
            contract.contract_id,
            brief.chars().count(),
            crate::brightdata::MAX_DESCRIPTION_CHARS
        );
        // Fitting must never come from quietly dropping a field.
        for field in &contract.required_fields {
            assert!(
                brief.contains(field.as_str()),
                "{} was left out of the {} brief",
                field,
                contract.contract_id
            );
        }
        assert!(crate::brightdata::BoundedPrompt::description(&brief).is_ok());
    }
}

#[test]
fn the_largest_custom_contract_still_produces_an_admissible_brief() {
    let mut contract = ExtractionContract::baseline();
    contract.contract_id = "all-registered-fields".to_owned();
    contract.required_fields = FieldName::all().to_vec();

    let brief = contract.collector_brief();
    assert!(
        brief.chars().count() <= crate::brightdata::MAX_DESCRIPTION_CHARS,
        "all-field brief has {} characters; the adapter limit is {}",
        brief.chars().count(),
        crate::brightdata::MAX_DESCRIPTION_CHARS
    );
    assert!(crate::brightdata::BoundedPrompt::description(&brief).is_ok());
    assert!(brief.starts_with(COMPACT_COLLECTOR_BRIEF_PREFIX));
    assert!(brief.contains("list of {field, source_url, source_excerpt}"));
    for field in FieldName::all() {
        assert!(brief.contains(field.as_str()), "brief omitted `{field}`");
    }
}

#[test]
fn the_brief_states_the_shape_of_the_field_a_name_cannot_describe() {
    let brief = ExtractionContract::hardware_grade().collector_brief();
    let evidence_shape = format!(
        "list of {{{}}}",
        crate::opportunity::SOURCE_EVIDENCE_KEYS.join(", ")
    );
    assert!(brief.contains(&evidence_shape));
}

#[test]
fn collector_brief_text_is_a_stable_external_protocol() {
    assert_eq!(
        ExtractionContract::baseline().collector_brief(),
        "For each hackathon or developer competition listed on the page, extract: \
             title; organizer; event_url; source_url; extracted_at (RFC 3339 UTC). \
             Return one object per event."
    );
}

#[test]
fn the_tightened_contract_is_a_strict_superset_of_the_baseline() {
    let baseline = ExtractionContract::baseline();
    let tightened = ExtractionContract::hardware_grade();
    for field in &baseline.required_fields {
        assert!(
            tightened.requires(*field),
            "{field} was dropped by the tightened contract"
        );
    }
    let added = tightened.newly_required_since(&baseline);
    assert!(added.contains(&FieldName::HardwarePrize));
    assert!(added.contains(&FieldName::SourceEvidence));
    assert!(added.contains(&FieldName::SubmissionDeadline));
    assert!(!added.contains(&FieldName::Title));
}
