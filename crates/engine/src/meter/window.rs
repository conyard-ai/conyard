//! The size of a usage window, estimated from the requests that ran before
//! a refusal. A missing token number stays unknown: it makes the size a
//! lower bound instead of zero (PLAN section 6).

/// One request of the run: when it ran and how many tokens it spent.
/// `tokens` is `None` when the run did not report a number.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub at: i64,
    pub tokens: Option<u64>,
}

/// The smallest and the largest known sum of one usage window.
#[derive(Debug, Clone, PartialEq)]
pub struct Size {
    pub lowest: u64,
    pub highest: u64,
    /// True when a counted request reported no tokens, so the sums are a
    /// lower bound of the real window.
    pub lower_bound: bool,
}

/// Refusals closer together than this count as the same refusal.
const TEN_MINUTES: i64 = 600;

/// The size of a usage window, from the requests before every refusal.
///
/// For each refusal the tokens of the requests in the `window_s` seconds
/// before it are summed; a refusal within ten minutes after the one before
/// it counts as the same one. A refusal with no request before it says nothing
/// and is left out. `None` when no refusal is left.
pub fn estimate(requests: &[Request], refused: &[i64], window_s: i64) -> Option<Size> {
    let mut refused: Vec<i64> = refused.to_vec();
    refused.sort_unstable();
    let mut sums: Vec<u64> = Vec::new();
    let mut lower_bound = false;
    let mut before: Option<i64> = None;
    for at in refused {
        // A refusal within ten minutes after the one before it is the same
        // refusal, so the chain always follows the refusal just before.
        let close = before.is_some_and(|prev| at.saturating_sub(prev) <= TEN_MINUTES);
        before = Some(at);
        if close {
            continue;
        }
        let from = at.saturating_sub(window_s);
        let (mut sum, mut counted) = (0_u64, 0_usize);
        for request in requests {
            if request.at < from || request.at >= at {
                continue;
            }
            counted += 1;
            match request.tokens {
                Some(tokens) => sum = sum.saturating_add(tokens),
                None => lower_bound = true,
            }
        }
        // Nothing is known about this window, for example because older requests were deleted.
        if counted == 0 {
            continue;
        }
        sums.push(sum);
    }
    Some(Size {
        lowest: *sums.iter().min()?,
        highest: *sums.iter().max()?,
        lower_bound,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(at: i64, tokens: Option<u64>) -> Request {
        Request { at, tokens }
    }

    #[test]
    fn sums_the_window_before_every_refusal() {
        let requests = [
            request(1_000, Some(10)),
            request(1_300, Some(20)),
            request(2_000, Some(40)),
            request(3_000, Some(100)),
        ];
        // The last request runs after both refusals and adds nothing.
        let size = estimate(&requests, &[1_500, 2_400], 600).unwrap();
        assert_eq!(size.lowest, 30);
        assert_eq!(size.highest, 40);
        assert!(!size.lower_bound);
    }

    #[test]
    fn a_refusal_close_to_the_one_before_is_the_same_one() {
        let requests = [request(1_000, Some(10)), request(2_400, Some(50))];
        // Each refusal is within ten minutes of the one before it, so only
        // the first one adds a sum.
        let size = estimate(&requests, &[1_500, 2_050, 2_600], 600).unwrap();
        assert_eq!(size.lowest, 10);
        assert_eq!(size.highest, 10);
    }

    #[test]
    fn a_request_without_tokens_makes_the_sums_a_lower_bound() {
        let requests = [
            request(1_000, Some(10)),
            request(1_200, None),
            request(2_000, Some(7)),
        ];
        let size = estimate(&requests, &[1_500, 2_600], 600).unwrap();
        assert_eq!(size.lowest, 7);
        assert_eq!(size.highest, 10);
        assert!(size.lower_bound);
    }

    #[test]
    fn no_refusal_or_no_request_before_one_gives_none() {
        assert!(estimate(&[request(1_000, Some(10))], &[], 600).is_none());
        assert!(estimate(&[request(1_000, Some(10))], &[1_000], 600).is_none());
        let size = estimate(&[request(5_000, Some(10))], &[1_000, 5_100], 600).unwrap();
        assert_eq!((size.lowest, size.highest), (10, 10));
    }
}
