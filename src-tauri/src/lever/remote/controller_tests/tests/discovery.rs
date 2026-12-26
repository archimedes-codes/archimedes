//! Candidate-address ordering tests for target discovery.

use super::super::order_candidates;

#[test]
fn order_candidates_prefers_rfc1918_then_ula_then_link_local() {
    let addrs = vec![
        "169.254.1.1:8080".to_string(), // link-local v4
        "192.168.1.1:8080".to_string(), // RFC1918 v4
        "[fd00::1]:8080".to_string(),   // ULA v6
        "[fe80::1]:8080".to_string(),   // link-local v6
        "8.8.8.8:8080".to_string(),     // public (other)
    ];
    let ordered = order_candidates(&addrs);
    assert_eq!(ordered[0], "192.168.1.1:8080", "RFC1918 v4 first");
    assert_eq!(ordered[1], "[fd00::1]:8080", "ULA v6 second");
    assert!(
        ordered[2] == "169.254.1.1:8080" || ordered[2] == "[fe80::1]:8080",
        "link-local third, got: {:?}",
        ordered
    );
    assert_eq!(ordered[4], "8.8.8.8:8080", "public last");
}

#[test]
fn order_candidates_handles_empty_and_single() {
    assert!(order_candidates(&[]).is_empty());
    let single = vec!["10.0.0.1:80".to_string()];
    assert_eq!(order_candidates(&single), single);
}

#[test]
fn order_candidates_classifies_10_and_172_and_192_ranges() {
    let addrs = vec![
        "10.0.0.1:80".to_string(),
        "172.16.0.1:80".to_string(),
        "172.31.255.255:80".to_string(),
        "192.168.1.1:80".to_string(),
        "172.15.0.1:80".to_string(), // below 172.16/12 — other
        "172.32.0.1:80".to_string(), // above 172.16/12 — other
    ];
    let ordered = order_candidates(&addrs);
    // The three RFC1918 ranges come first, in the order they appeared.
    assert_eq!(ordered[0], "10.0.0.1:80");
    assert_eq!(ordered[1], "172.16.0.1:80");
    assert_eq!(ordered[2], "172.31.255.255:80");
    assert_eq!(ordered[3], "192.168.1.1:80");
    // The two out-of-range 172 addresses go to "other" (last).
    assert_eq!(ordered[4], "172.15.0.1:80");
    assert_eq!(ordered[5], "172.32.0.1:80");
}
