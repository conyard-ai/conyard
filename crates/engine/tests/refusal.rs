//! Table tests for reading provider refusals and choosing what to do next.

use conyard_engine::refusal::{Next, Refusal, next, read};

const NO_MONEY: &str = "no money left; add credits or check billing";
const WRONG_KEY: &str = "wrong key; check the key in settings";
const UNKNOWN: &str = "refused for an unknown reason; ask the user";

#[test]
fn reads_each_refusal_from_codes_and_words() {
    let cases = [
        // Too fast: 429 and rate-limit words.
        (
            r#"{"type":"retry","error":{"status":429}}"#,
            Refusal::TooFast,
        ),
        (
            r#"{"type":"error","error":{"status":"429","message":"Slow down"}}"#,
            Refusal::TooFast,
        ),
        (
            r#"{"type":"error","error":{"type":"rate_limit_error","message":"Too many requests"}}"#,
            Refusal::TooFast,
        ),
        // Used up: 429 with quota, daily/monthly limit, or used-up plan, and words alone.
        (
            r#"{"type":"retry","error":{"status":429,"message":"Quota exceeded"}}"#,
            Refusal::UsedUp,
        ),
        (
            r#"{"type":"error","error":{"status":429,"message":"Daily limit reached"}}"#,
            Refusal::UsedUp,
        ),
        (
            r#"{"type":"error","error":{"status":429,"message":"Monthly limit reached"}}"#,
            Refusal::UsedUp,
        ),
        (
            r#"{"type":"error","error":{"status":429,"message":"Your plan is used up"}}"#,
            Refusal::UsedUp,
        ),
        (
            r#"{"type":"error","error":{"message":"Weekly quota used up"}}"#,
            Refusal::UsedUp,
        ),
        // No money: 402 and credits, balance or billing words.
        (
            r#"{"type":"error","error":{"status":402}}"#,
            Refusal::NoMoney,
        ),
        (
            r#"{"type":"error","error":{"message":"You have no credits left"}}"#,
            Refusal::NoMoney,
        ),
        (
            r#"{"type":"retry","error":{"message":"Account balance too low"}}"#,
            Refusal::NoMoney,
        ),
        (
            r#"{"type":"error","error":{"message":"Billing is not set up"}}"#,
            Refusal::NoMoney,
        ),
        // A load balancer is no account, so nothing may be switched off because of it.
        (
            r#"{"type":"error","error":{"message":"upstream load balancer closed the connection"}}"#,
            Refusal::Unknown,
        ),
        (
            r#"{"type":"error","error":{"message":"load-balancer rate limit"}}"#,
            Refusal::TooFast,
        ),
        // Wrong key: 401, 403 and key words.
        (
            r#"{"type":"error","error":{"status":401}}"#,
            Refusal::WrongKey,
        ),
        (
            r#"{"type":"error","error":{"status":403}}"#,
            Refusal::WrongKey,
        ),
        (
            r#"{"type":"error","error":{"message":"Invalid API key sk-secret"}}"#,
            Refusal::WrongKey,
        ),
        // Provider down: 5xx and transport errors.
        (
            r#"{"type":"error","error":{"status":500}}"#,
            Refusal::ProviderDown,
        ),
        (
            r#"{"type":"retry","error":{"status":503,"message":"Bad gateway"}}"#,
            Refusal::ProviderDown,
        ),
        (
            r#"{"type":"error","error":{"status":529}}"#,
            Refusal::ProviderDown,
        ),
        (
            r#"{"type":"error","error":{"type":"provider.transport"}}"#,
            Refusal::ProviderDown,
        ),
        (
            r#"{"type":"retry","error":{"message":"Connection refused"}}"#,
            Refusal::ProviderDown,
        ),
        (
            r#"{"type":"error","error":{"type":"provider.no-route","status":404}}"#,
            Refusal::ProviderDown,
        ),
        (
            r#"{"type":"error","error":{"status":400,"message":"Model unavailable: no model for this key"}}"#,
            Refusal::ProviderDown,
        ),
        (
            r#"{"type":"error","error":{"status":408,"message":"Timed out waiting for response headers"}}"#,
            Refusal::ProviderDown,
        ),
        // Unknown: anything else in a readable line.
        (
            r#"{"type":"error","error":{"status":418,"message":"A teapot"}}"#,
            Refusal::Unknown,
        ),
        (
            r#"{"type":"retry","error":{"type":"something_new"}}"#,
            Refusal::Unknown,
        ),
        // OpenCode's nested `data` is also read.
        (
            r#"{"type":"error","error":{"name":"ProviderAuthError","data":{"message":"Unauthorized","statusCode":401}}}"#,
            Refusal::WrongKey,
        ),
    ];
    for (input, expected) in cases {
        assert_eq!(read(input), Some(expected), "{input}");
    }
}

#[test]
fn other_events_and_broken_lines_return_none() {
    let cases = [
        "",
        "not json",
        r#"{"type":"error""#,
        "[]",
        r#"{"type":"text","error":{"status":429}}"#,
        r#"{"type":"step_finish","part":{"reason":"stop"}}"#,
        r#"{"type":"error"}"#,
        r#"{"type":"retry","error":"rate limited"}"#,
        r#"{"type":"error","error":{}}"#,
        r#"{"type":"error","error":null}"#,
    ];
    for input in cases {
        assert_eq!(read(input), None, "should reject: {input}");
    }
}

#[test]
fn next_answers_waits_rests_and_switch_off() {
    let now = 1_000_000;
    let cases = [
        (Refusal::TooFast, 0, None, Next::Wait(now + 5)),
        (Refusal::TooFast, 1, None, Next::Wait(now + 10)),
        (Refusal::TooFast, 2, None, Next::Wait(now + 20)),
        (Refusal::TooFast, 5, None, Next::Wait(now + 160)),
        (Refusal::TooFast, 6, None, Next::Wait(now + 300)),
        (Refusal::TooFast, u32::MAX, None, Next::Wait(now + 300)),
        (Refusal::TooFast, 0, Some(now + 42), Next::Wait(now + 42)),
        (
            Refusal::UsedUp,
            0,
            Some(now + 7_200),
            Next::Rest(now + 7_200),
        ),
        (Refusal::UsedUp, u32::MAX, None, Next::Rest(now + 3_600)),
        (Refusal::ProviderDown, u32::MAX, None, Next::Wait(now + 300)),
        (Refusal::NoMoney, 0, None, Next::SwitchOff(NO_MONEY.into())),
        (
            Refusal::WrongKey,
            0,
            None,
            Next::SwitchOff(WRONG_KEY.into()),
        ),
        (Refusal::Unknown, 0, None, Next::SwitchOff(UNKNOWN.into())),
    ];
    for (refusal, tries, reset, expected) in cases {
        assert_eq!(
            next(refusal, tries, now, reset),
            expected,
            "{refusal:?}, {tries}"
        );
    }
}

#[test]
fn reasons_are_plain_and_huge_times_do_not_overflow() {
    for reason in [NO_MONEY, WRONG_KEY, UNKNOWN] {
        assert!(
            reason
                .chars()
                .all(|c| c.is_ascii_alphabetic() || c.is_ascii_punctuation() || c == ' '),
            "{reason}"
        );
        assert!(
            !reason.contains("sk-") && !reason.contains("429"),
            "{reason}"
        );
    }
    assert_eq!(
        next(Refusal::TooFast, u32::MAX, i64::MAX, None),
        Next::Wait(i64::MAX)
    );
    assert_eq!(
        next(Refusal::UsedUp, 0, i64::MAX, None),
        Next::Rest(i64::MAX)
    );
}
