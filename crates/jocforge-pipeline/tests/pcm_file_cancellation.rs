// pattern: Imperative Shell
use jocforge_pipeline::{
    encode_request::{EncodeEvent, EncodePhase},
    pcm_encode::{
        ChannelLayout, PcmEncodeError, PcmFileRequest, PcmSampleFormat, encode_pcm_file_with_events,
    },
};
use std::{
    fs,
    sync::atomic::{AtomicBool, Ordering},
};

#[test]
fn cancellation_during_metering_or_after_last_callback_discards_the_output() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("test.pcm");
    fs::write(&input, vec![0; 1537 * 6 * 2]).unwrap();
    let output = directory.path().join("cancelled.ec3");
    let request = PcmFileRequest::raw(
        &input,
        &output,
        ChannelLayout::FiveOne,
        PcmSampleFormat::S16Le,
    );
    for target in [EncodePhase::Metering, EncodePhase::Encoding] {
        let cancelled = AtomicBool::new(false);
        let progress = |event| match (target, event) {
            (EncodePhase::Metering, EncodeEvent::Progress(EncodePhase::Metering, 1, _)) => {
                cancelled.store(true, Ordering::Relaxed);
            }
            (EncodePhase::Encoding, EncodeEvent::Progress(EncodePhase::Encoding, done, total))
                if done == total =>
            {
                cancelled.store(true, Ordering::Relaxed);
            }
            _ => (),
        };
        assert!(matches!(
            encode_pcm_file_with_events(&request, Some(&progress), &cancelled),
            Err(PcmEncodeError::Cancelled)
        ));
        assert!(!output.exists());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }
}
