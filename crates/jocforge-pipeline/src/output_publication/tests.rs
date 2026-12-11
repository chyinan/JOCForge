use super::{
    Flat7xOutputAppendFailure, Flat7xOutputAppendRejection, ProgrammeOutputStaging,
    SourceFrameOutputStageError, persist_flat7x_candidate_failure, validate_candidate_output_pair,
};
use jocforge_application::{
    PreparedJobInput, SelectedAdmResourcePayloads,
    flat7x_pair_output::Flat7xStreamVerifier,
    output_publication::{AttemptId, OutputRootBindingError, OutputStagingOwnerId},
    prepare_selected_job_input,
};
use jocforge_application::{ProgrammeId, ResourceIdentity, SelectedWaveDescriptor};
use jocforge_domain::{
    joc::emdf::metadata_owner::test_support::Flat7xReceiptGateMetadataTestInputs,
    profile::Flat7xI0D0TargetPlan,
    publication::{Flat7xAuAppendReceiptCandidate, test_support::Flat7xAuAppendTestFixture},
    timeline::CodecSourceIndex,
};
use serde_json::Value;
use std::{
    fs,
    io::Cursor,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

const AXML: &[u8] = include_bytes!(
    "../../../jocforge-domain/tests/fixtures/selected_adm_graph/source_metadata.xml"
);
const CHNA: &[u8] = include_bytes!(
    "../../../jocforge-domain/tests/fixtures/selected_adm_graph/source_track_associations.bin"
);
const DBMD: &[u8] = include_bytes!(
    "../../../jocforge-domain/tests/fixtures/selected_adm_graph/source_metadata.dbmd"
);
const JOB_VECTORS: &[u8] = include_bytes!(
    "../../../jocforge-domain/tests/fixtures/job_configuration/job-configuration-vectors.json"
);
const F15_PAIR_VECTORS: &[u8] = include_bytes!(
    "../../../../outputs/IMPLEMENTER_SUPPLEMENTS/FLAT7X-F15-RECEIPT-PAIR-INPUT-ONLY-V1/INPUT-ONLY-VECTORS.json"
);
const METADATA_OWNER_VECTORS: &[u8] = include_bytes!(
    "../../../jocforge-domain/tests/fixtures/metadata_owner/METADATA-OWNER-VECTORS.json"
);
const METADATA_PUBLIC_PROVIDER: &[u8] = include_bytes!(
    "../../../jocforge-domain/tests/fixtures/metadata_owner/metadata-public-provider.json"
);
const METADATA_WRAPPER_CONFIG: &[u8] = include_bytes!(
    "../../../jocforge-domain/tests/fixtures/metadata_owner/metadata-wrapper-config.json"
);
const KEYLESS_INTEGRITY_PROVIDER: &[u8] = include_bytes!(
    "../../../jocforge-domain/tests/fixtures/integrity_owner/integrity-public-provider.json"
);

struct ScratchDirectory(PathBuf);

impl ScratchDirectory {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock is after the epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "jocforge-output-binding-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("create isolated output binding directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn prepared_job(programme_label: &str) -> PreparedJobInput {
    let vectors: Value = serde_json::from_slice(JOB_VECTORS).expect("job vectors");
    let case = &vectors["config_cases"][0];
    let descriptor = &case["pcm_descriptor"];
    let wave = SelectedWaveDescriptor::new(
        descriptor["sample_rate"].as_u64().unwrap() as u32,
        descriptor["channels"].as_u64().unwrap() as u16,
        descriptor["pcm_bits"].as_u64().unwrap() as u16,
    );
    let (resource, spans) = selected_resource();
    prepare_selected_job_input(
        ProgrammeId::new(programme_label).expect("programme id"),
        case["input_xml"].as_str().unwrap().as_bytes(),
        wave,
        descriptor["source_samples"].as_u64().unwrap(),
        ResourceIdentity::from_bytes(&resource),
        metadata_payloads(&resource, &spans),
    )
    .expect("selected input fixture is admissible")
}

fn selected_resource() -> (Arc<[u8]>, [Range<usize>; 3]) {
    let mut bytes = b"RIFF\0\0\0\0WAVE".to_vec();
    append_chunk(&mut bytes, *b"fmt ", &selected_format_payload());
    append_chunk(&mut bytes, *b"data", &[0_u8; 114]);
    let axml = append_chunk(&mut bytes, *b"axml", AXML);
    let chna = append_chunk(&mut bytes, *b"chna", CHNA);
    let dbmd = append_chunk(&mut bytes, *b"dbmd", DBMD);
    let riff_size = u32::try_from(bytes.len() - 8).unwrap();
    bytes[4..8].copy_from_slice(&riff_size.to_le_bytes());
    (Arc::from(bytes.into_boxed_slice()), [axml, chna, dbmd])
}

fn selected_format_payload() -> Vec<u8> {
    let mut format = Vec::with_capacity(16);
    format.extend_from_slice(&1_u16.to_le_bytes());
    format.extend_from_slice(&38_u16.to_le_bytes());
    format.extend_from_slice(&48_000_u32.to_le_bytes());
    format.extend_from_slice(&5_472_000_u32.to_le_bytes());
    format.extend_from_slice(&114_u16.to_le_bytes());
    format.extend_from_slice(&24_u16.to_le_bytes());
    format
}

fn append_chunk(bytes: &mut Vec<u8>, id: [u8; 4], payload: &[u8]) -> Range<usize> {
    bytes.extend_from_slice(&id);
    bytes.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
    let start = bytes.len();
    bytes.extend_from_slice(payload);
    let end = bytes.len();
    if payload.len() % 2 != 0 {
        bytes.push(0);
    }
    start..end
}

fn metadata_payloads<'a>(
    resource: &'a [u8],
    spans: &'a [Range<usize>; 3],
) -> SelectedAdmResourcePayloads<'a> {
    SelectedAdmResourcePayloads::new(
        &resource[spans[0].clone()],
        spans[0].start as u64,
        &resource[spans[1].clone()],
        spans[1].start as u64,
        &resource[spans[2].clone()],
        spans[2].start as u64,
    )
}

fn flat7x_receipt_pair_fixture() -> Flat7xAuAppendTestFixture {
    Flat7xAuAppendTestFixture::positive_pair(Flat7xReceiptGateMetadataTestInputs {
        f15_pair_vectors: F15_PAIR_VECTORS,
        metadata_owner_vectors: METADATA_OWNER_VECTORS,
        metadata_public_provider: METADATA_PUBLIC_PROVIDER,
        metadata_wrapper_config: METADATA_WRAPPER_CONFIG,
        keyless_integrity_provider: KEYLESS_INTEGRITY_PROVIDER,
    })
}

fn synthetic_pair_finalize_proposal(
    fixture: &Flat7xAuAppendTestFixture,
) -> jocforge_domain::publication::Flat7xAuFinalizeProposal {
    let proposal = fixture.append_proposal(fixture.attempt_id()).unwrap();
    let ledger = proposal.ledger_entry().clone();
    let receipt = Flat7xAuAppendReceiptCandidate::new(
        fixture.attempt_id().to_owned(),
        ledger.au_index(),
        ledger.offset(),
        ledger.length(),
        vec![u64::from(ledger.length())],
        *ledger.au_sha256(),
        ledger.frame_crc_residuals().0,
        ledger.frame_crc_residuals().1,
        true,
        true,
    );
    proposal
        .complete(receipt)
        .unwrap()
        .after_owner()
        .clone()
        .prepare_finalize()
        .unwrap()
}

fn flat7x_output_binding(
    programme_label: &str,
    attempt_id: AttemptId,
) -> jocforge_application::output_publication::ProgrammeOutputBinding {
    let prepared = prepared_job(programme_label);
    jocforge_application::output_publication::test_support::bind_output_for_profile_for_test(
        &prepared,
        attempt_id,
        OutputStagingOwnerId::new(&format!(
            "flat7x-in-memory-{programme_label}-{}",
            attempt_id.value()
        ))
        .unwrap(),
        jocforge_application::meter_source_bridge::resolve_selected_profile(&jocforge_application::meter_source_bridge::EncodingProfile::selected_with_joc_reconstruction_layout(jocforge_application::meter_source_bridge::JocReconstructionLayout::Flat7x)).unwrap(),
    )
    .unwrap()
}

fn unused_staging_directory() -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock is after the epoch")
        .as_nanos();
    std::env::temp_dir().join(format!("jocforge-flat7x-memory-{unique}"))
}

#[test]
fn flat7x_staging_rejects_attempt_mismatch_before_memory_write_or_file_open() {
    let fixture = flat7x_receipt_pair_fixture();
    let binding = flat7x_output_binding("wash-synthetic-programme-01", AttemptId::new(8));
    let directory = unused_staging_directory();
    let staging = ProgrammeOutputStaging::new(&directory, &binding);
    let staging_path = staging.staging_path();
    let mut sink = Cursor::new(Vec::new());

    let failure = match staging.append_flat7x_au_to_memory_for_test(
        &binding,
        &mut sink,
        fixture.append_proposal(fixture.attempt_id()).unwrap(),
    ) {
        Err(failure) => failure,
        Ok(_) => panic!("an attempt mismatch must be rejected before append"),
    };

    assert!(matches!(
        failure,
        Flat7xOutputAppendFailure::Rejected {
            reason: Flat7xOutputAppendRejection::AttemptMismatch,
            ..
        }
    ));
    assert!(sink.get_ref().is_empty());
    assert!(!staging_path.exists());
}

#[test]
fn flat7x_staging_rejects_programme_mismatch_before_memory_write_or_file_open() {
    let fixture = flat7x_receipt_pair_fixture();
    let binding = flat7x_output_binding("another-synthetic-programme", AttemptId::new(7));
    let directory = unused_staging_directory();
    let staging = ProgrammeOutputStaging::new(&directory, &binding);
    let staging_path = staging.staging_path();
    let mut sink = Cursor::new(Vec::new());

    let failure = match staging.append_flat7x_au_to_memory_for_test(
        &binding,
        &mut sink,
        fixture.append_proposal(fixture.attempt_id()).unwrap(),
    ) {
        Err(failure) => failure,
        Ok(_) => panic!("a programme mismatch must be rejected before append"),
    };

    assert!(matches!(
        failure,
        Flat7xOutputAppendFailure::Rejected {
            reason: Flat7xOutputAppendRejection::ProgrammeMismatch,
            ..
        }
    ));
    assert!(sink.get_ref().is_empty());
    assert!(!staging_path.exists());
}

/// An owned buffer has no filesystem to sync into: the attempt bytes and the readback are the same
/// storage, so the memory sink answers durable and the matched pair commits. The browser path
/// depends on this — a rejection here retires every fully receipted pair.
///
/// The shadow staging file must still never appear: routing to memory means the staging path is
/// untouched, which is the property this test exists to protect now.
#[test]
fn flat7x_staging_routes_receipted_pair_to_memory_sink_without_touching_the_filesystem() {
    let fixture = flat7x_receipt_pair_fixture();
    let binding = flat7x_output_binding("wash-synthetic-programme-01", AttemptId::new(7));
    let directory = unused_staging_directory();
    let staging = ProgrammeOutputStaging::new(&directory, &binding);
    let staging_path = staging.staging_path();
    let expected_bytes = fixture.expected_bytes();
    let mut sink = Cursor::new(Vec::new());

    let after = staging
        .append_flat7x_au_to_memory_for_test(
            &binding,
            &mut sink,
            fixture.append_proposal(fixture.attempt_id()).unwrap(),
        )
        .expect("the matched pair should commit into the owned buffer");

    assert!(after.receipt().file_fsync());
    assert_eq!(sink.into_inner(), expected_bytes);
    assert!(!staging_path.exists());
}

#[test]
fn staging_preflight_accepts_the_same_binding_and_rejects_cross_programme_or_stale_attempt() {
    let prepared_a = prepared_job("programme-A");
    let prepared_b = prepared_job("programme-B");
    let binding_a =
        jocforge_application::output_publication::test_support::bind_selected_output_for_test(
            &prepared_a,
            AttemptId::new(0),
            OutputStagingOwnerId::new("opaque-programme-A-attempt-0").unwrap(),
        )
        .unwrap();
    let binding_b =
        jocforge_application::output_publication::test_support::bind_selected_output_for_test(
            &prepared_b,
            AttemptId::new(0),
            OutputStagingOwnerId::new("opaque-programme-B-attempt-0").unwrap(),
        )
        .unwrap();
    let restarted_a =
        jocforge_application::output_publication::test_support::bind_selected_output_for_test(
            &prepared_a,
            AttemptId::new(1),
            OutputStagingOwnerId::new("opaque-programme-A-attempt-1").unwrap(),
        )
        .unwrap();

    let directory = ScratchDirectory::new();
    let staging = ProgrammeOutputStaging::new(directory.path(), &binding_a);
    let staging_path = staging.staging_path();
    assert!(!staging_path.exists());

    assert!(staging.validate_binding(&binding_a).is_ok());
    assert_eq!(
        staging.validate_binding(&binding_b),
        Err(OutputRootBindingError::ProgrammeIdentityMismatch)
    );
    assert_eq!(
        staging.validate_binding(&restarted_a),
        Err(OutputRootBindingError::AttemptIdentityMismatch)
    );
    assert!(
        !staging_path.exists(),
        "rejected cross-root preflight must not create or write the staging file"
    );
    assert!(!staging.is_abandoned());
}

#[test]
fn candidate_output_pair_requires_the_same_source_and_exact_append_bytes() {
    let frame = [0x0b, 0x77, 0xa5];
    let mut different_frame = frame;
    different_frame[2] ^= 0xff;

    assert!(matches!(
        validate_candidate_output_pair(
            &CodecSourceIndex::new(2),
            &frame,
            &CodecSourceIndex::new(2),
            Some(&frame),
        ),
        Ok(true)
    ));
    assert!(matches!(
        validate_candidate_output_pair(
            &CodecSourceIndex::new(0),
            &frame,
            &CodecSourceIndex::new(0),
            None,
        ),
        Ok(false)
    ));
    assert!(matches!(
        validate_candidate_output_pair(
            &CodecSourceIndex::new(2),
            &frame,
            &CodecSourceIndex::new(3),
            Some(&frame),
        ),
        Err(SourceFrameOutputStageError::CandidateSourceMismatch)
    ));
    assert!(matches!(
        validate_candidate_output_pair(
            &CodecSourceIndex::new(2),
            &frame,
            &CodecSourceIndex::new(2),
            Some(&different_frame),
        ),
        Err(SourceFrameOutputStageError::CandidateFrameMismatch)
    ));
}

#[test]
fn failed_candidate_capture_retains_partial_extent_and_records_failure_status() {
    let directory = ScratchDirectory::new();
    let candidate_path = directory.path().join("flat7x.candidate.ec3");
    let partial_bytes = b"partial candidate stream";
    fs::write(&candidate_path, partial_bytes).unwrap();

    let failure_path = persist_flat7x_candidate_failure(
        &candidate_path,
        "attempt-test",
        6_656,
        Some(u64::try_from(partial_bytes.len()).unwrap()),
        "synthetic extent failure",
    )
    .unwrap();
    let receipt = fs::read_to_string(failure_path).unwrap();

    assert_eq!(fs::read(&candidate_path).unwrap(), partial_bytes);
    assert!(receipt.contains("status=FAILED_CANDIDATE_PARTIAL_EXTENT\n"));
    assert!(receipt.contains("attempt_id=attempt-test\n"));
    assert!(receipt.contains("expected_bytes=6656\n"));
    assert!(receipt.contains(&format!("observed_bytes=Some({})\n", partial_bytes.len())));
    assert!(receipt.contains("production_allowed=false\n"));
    assert!(receipt.contains("programme_done=false\n"));
}

#[test]
fn synthetic_candidate_stage_writes_receipt_checked_bytes_without_production_authority() {
    let fixture = flat7x_receipt_pair_fixture();
    let finalize = synthetic_pair_finalize_proposal(&fixture);
    let stream_bytes = fixture.expected_bytes();
    let directory = ScratchDirectory::new();
    let candidate_path = directory.path().join("synthetic.candidate.ec3");
    let stage =
        Flat7xStreamVerifier::new(Flat7xI0D0TargetPlan::approved_contract(), &finalize).unwrap();

    let source_path = directory.path().join("staged.ec3");
    fs::write(&source_path, &stream_bytes).unwrap();
    let mut source = fs::File::open(source_path).unwrap();
    let receipt =
        super::write_flat7x_candidate_stage_file(candidate_path.clone(), &mut source, stage)
            .unwrap();

    assert_eq!(receipt.attempt_id(), fixture.attempt_id());
    assert_eq!(receipt.candidate_path(), candidate_path.as_path());
    assert_eq!(
        receipt.bytes_written(),
        u64::try_from(stream_bytes.len()).unwrap()
    );
    assert!(receipt.file_sync_completed());
    assert!(receipt.parent_sync_completed());
    assert!(!receipt.production_allowed());
    assert!(!receipt.final_exposure_allowed());
    assert_eq!(fs::read(candidate_path).unwrap(), stream_bytes);
}

#[test]
fn native_pair_capture_rejects_changed_i0_d0_and_file_extent() {
    let fixture = flat7x_receipt_pair_fixture();
    let finalize = synthetic_pair_finalize_proposal(&fixture);
    let target = Flat7xI0D0TargetPlan::approved_contract();
    let directory = ScratchDirectory::new();
    let source_path = directory.path().join("staged.ec3");
    for (name, changed) in [
        ("i0", Some(0)),
        ("d0", Some(usize::from(target.i0().frame_bytes()))),
        ("truncated", None),
    ] {
        let mut bytes = fixture.expected_bytes();
        if let Some(offset) = changed {
            bytes[offset] ^= 1;
        } else {
            bytes.pop();
        }
        fs::write(&source_path, bytes).unwrap();
        let mut source = fs::File::open(&source_path).unwrap();
        let path = directory.path().join(format!("{name}.candidate.ec3"));
        let verifier = Flat7xStreamVerifier::new(target, &finalize).unwrap();
        assert!(
            super::write_flat7x_candidate_stage_file(path, &mut source, verifier).is_err(),
            "{name} mutation"
        );
    }
}
