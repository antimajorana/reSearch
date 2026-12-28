use super::*;

fn event(seq: u64, kind: &str, payload: Value) -> Event {
    Event {
        seq,
        kind: kind.into(),
        payload,
        session: "s-research-status".into(),
        ts_ms: 1_767_225_600_000,
        schema_version: 1,
        prev_hash: String::new(),
        event_hash: String::new(),
    }
}

#[test]
fn navier_stokes_endpoint_criterion_requires_matching_evidence() {
    // Fixture metadata from the user-supplied DOI, with a synthetic numbered passage.
    let setup = event(
        1,
        "solve.setup",
        json!({
            "statement": "Study 3D Navier–Stokes regularity.", "work_together": true
        }),
    );
    let search = event(
        2,
        "literature.fetched",
        json!({
            "provider": "crossref", "query": "10.1070/RM2003v058n02ABEH000609", "count": 1
        }),
    );
    let mut req = json!({
        "setup_seq": 1, "branch_id": 0, "claim": "Does a uniform L∞ₜL³ₓ bound prevent finite-time blowup?",
        "scope": "Compare the endpoint criterion on R³, the solution class, and the finite-time conclusion.",
        "status": "Open problem supported by literature", "searches": [2]
    });
    let events = vec![setup, search];
    assert!(assessment(&req, &events, (1, 0), |_| unreachable!()).is_err());
    req["status"] = json!("Preliminary search, inconclusive");
    let prelim = assessment(&req, &events, (1, 0), |_| unreachable!()).unwrap();
    assert!(prelim["qualifier"].as_str().unwrap().contains("unverified"));
    req["status"] = json!("Established under additional assumptions");
    req["passage"] = json!({"source_seq": 3, "start": 12, "end": 13});
    let checked = assessment(&req, &events, (1, 0), |_| Ok(json!({
        "source": {"title": "Escauriaza, Seregin and Šverák (2003)", "origin": "doi:10.1070/RM2003v058n02ABEH000609"},
        "start": 12, "end": 13,
        "excerpt": "12\tFixture paraphrase: the endpoint L∞(0,T; L³(R³)) condition implies regularity under the theorem's solution assumptions.\n"
    }))).unwrap();
    assert_eq!(
        checked["searches"][0]["fetched_at_ms"],
        1_767_225_600_000_i64
    );
    assert_eq!(checked["passage"]["start"], 12);
    let mut events = events;
    events.push(event(4, EVENT, checked));
    let context = guided_context(&events);
    assert!(assessment(&req, &events, (1, 0), |_| unreachable!())
        .unwrap_err()
        .contains("another view"));
    req["assessment_seq"] = json!(4);
    assert!(assessment(&req, &events, (1, 0), |_| Ok(checked_fixture_passage())).is_ok());
    assert!(context.contains("Established under additional assumptions"));
    assert!(context.contains("10.1070/RM2003v058n02ABEH000609"));
    assert!(context.contains("endpoint L∞"));
    assert!(records(&events, (1, 5)).is_empty());
    assert!(records(&events, (5, 0)).is_empty());
    assert!(guided_context(&[]).contains("say novelty or open status is unverified"));
}

fn checked_fixture_passage() -> Value {
    json!({"start":12, "end":13, "excerpt":"Endpoint regularity, with conditions."})
}

#[test]
fn omitted_assessments_are_identified_without_clipping_the_source() {
    let mut events = vec![event(
        1,
        "solve.setup",
        json!({"work_together":true, "statement":"Test"}),
    )];
    for seq in 2..=8 {
        events.push(event(
            seq,
            EVENT,
            json!({"setup_seq":1,"branch_id":0,"claim":format!("claim {seq}")}),
        ));
    }
    let context = guided_context(&events);
    assert_eq!(included(&records(&events, (1, 0))).len(), 6);
    assert!(
        context.contains("omitted records")
            && context.contains("claim 8")
            && !context.contains("claim 2")
    );
    events.push(event(
        9,
        EVENT,
        json!({"setup_seq":1,"branch_id":0,"claim":"large","excerpt":"λ".repeat(7600)}),
    ));
    assert!(included(&records(&events, (1, 0))).is_empty());
    let context = guided_context(&events);
    assert!(context.contains("omitted records") && !context.contains('λ'));
}

#[test]
fn assessment_rejects_stale_setup_and_cross_session_receipts() {
    let req = json!({
        "setup_seq": 1, "branch_id": 0, "claim": "Is the direction novel?",
        "scope": "Search unavailable.", "status": "Newly proposed question", "searches": [7]
    });
    assert!(assessment(&req, &[], (1, 5), |_| unreachable!())
        .unwrap_err()
        .contains("changed"));
    assert!(assessment(&req, &[], (1, 0), |_| unreachable!())
        .unwrap_err()
        .contains("receipt"));
}
