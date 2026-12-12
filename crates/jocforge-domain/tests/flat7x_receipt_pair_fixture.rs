// Repository-only: Cargo excludes tests/*.rs but ships the fixture used by the unit tests.
#[test]
fn packaged_flat7x_receipt_pair_matches_the_sealed_input() {
    let packaged: &[u8] =
        include_bytes!("fixtures/metadata_owner/FLAT7X-F15-RECEIPT-PAIR-INPUT-ONLY-V1.json");
    let sealed: &[u8] = include_bytes!(
        "../../../outputs/IMPLEMENTER_SUPPLEMENTS/FLAT7X-F15-RECEIPT-PAIR-INPUT-ONLY-V1/INPUT-ONLY-VECTORS.json"
    );
    assert!(
        packaged == sealed,
        "packaged Flat7x input differs from its sealed source"
    );
}
