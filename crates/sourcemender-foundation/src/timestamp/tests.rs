use super::*;

#[test]
fn accepts_numeric_and_zulu_utc_forms() {
    let numeric = UtcTimestamp::parse("2026-07-25T12:30:00+00:00").unwrap();
    let zulu = UtcTimestamp::parse("2026-07-25T12:30:00Z").unwrap();
    assert_eq!(numeric, zulu);
}

#[test]
fn rejects_non_utc_offsets() {
    assert!(UtcTimestamp::parse("2026-07-25T08:30:00-04:00").is_err());
}

#[test]
fn typed_conversion_requires_utc_and_preserves_the_instant() {
    let local = OffsetDateTime::parse("2026-07-25T08:30:00.125-04:00", &Rfc3339).unwrap();
    assert!(UtcTimestamp::try_from(local).is_err());

    let utc = UtcTimestamp::try_from(local.to_offset(UtcOffset::UTC)).unwrap();
    assert_eq!(utc.to_rfc3339(), "2026-07-25T12:30:00.125Z");
}

#[test]
fn typed_conversion_rejects_years_rfc3339_cannot_represent() {
    let negative_year = time::Date::from_calendar_date(-1, time::Month::January, 1)
        .unwrap()
        .midnight()
        .assume_utc();

    assert!(negative_year.format(&Rfc3339).is_err());
    assert!(UtcTimestamp::try_from(negative_year).is_err());
}

#[test]
fn rejects_malformed_timestamps() {
    for value in ["", "2026-08-17", "not-a-time", "2026-13-40T99:00:00Z"] {
        assert!(UtcTimestamp::parse(value).is_err(), "accepted {value}");
    }
}

#[test]
fn emits_numeric_utc_offset_spelling() {
    let timestamp = UtcTimestamp::parse("2026-07-25T12:30:00Z").unwrap();
    assert_eq!(
        timestamp.to_rfc3339_with_numeric_offset(),
        "2026-07-25T12:30:00+00:00"
    );
}

#[test]
fn total_formatter_matches_the_rfc3339_formatter() {
    for value in [
        "2026-07-25T12:30:00Z",
        "2026-07-25T12:30:00.1Z",
        "2026-07-25T12:30:00.123456789Z",
        "1999-12-31T23:59:59.001Z",
    ] {
        let timestamp = UtcTimestamp::parse(value).unwrap();
        assert_eq!(
            timestamp.to_rfc3339(),
            timestamp.as_datetime().format(&Rfc3339).unwrap()
        );
    }
}

#[test]
fn timestamps_round_trip_through_text_and_json() {
    let timestamp: UtcTimestamp = "2026-08-17T12:30:00.125Z".parse().unwrap();
    let encoded = serde_json::to_string(&timestamp).unwrap();
    let decoded: UtcTimestamp = serde_json::from_str(&encoded).unwrap();
    let escaped: UtcTimestamp = serde_json::from_str(r#""\u0032026-08-17T12:30:00.125Z""#).unwrap();

    assert_eq!(timestamp.to_string(), "2026-08-17T12:30:00.125Z");
    assert_eq!(encoded, r#""2026-08-17T12:30:00.125Z""#);
    assert_eq!(decoded, timestamp);
    assert_eq!(escaped, timestamp);
    assert!(serde_json::from_str::<UtcTimestamp>(r#""2026-08-17""#).is_err());
}

#[test]
fn now_is_canonical_utc_without_subseconds() {
    let now = UtcTimestamp::now();
    let text = now.to_rfc3339();

    assert!(text.ends_with('Z'));
    assert!(!text.contains('.'));
    assert_eq!(UtcTimestamp::parse(&text).unwrap(), now);
}
