// pattern: Imperative Shell
//! Measures the public session. Arguments: layout, idx3/idx4, frame count, push
//! size, interleaved/planar, and eager/pressure output polling.

#[cfg(target_arch = "wasm32")]
fn main() {
    eprintln!("The PCM session benchmark requires a native executable");
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use jocforge_pipeline::pcm_stream::{
        ChannelLayout, CodecRateProfile, JocReconstructionLayout, PcmEncoderSession,
        PcmStreamConfig, PullResult, SelectedDrcProfile, SpeakerRole,
    };
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::{env, f64::consts::TAU, time::Instant};

    const RATE: usize = 48_000;
    let args: Vec<_> = env::args().skip(1).collect();
    let [layout, profile, frames, chunk, storage, polling] = args.as_slice() else {
        return Err(
            "expected LAYOUT idx3|idx4 FRAMES PUSH_FRAMES interleaved|planar eager|pressure".into(),
        );
    };
    let layout: ChannelLayout = layout.parse()?;
    let joc_layout = match profile.as_str() {
        "idx3" => JocReconstructionLayout::ExistingSelectedFivePointOne,
        "idx4" => JocReconstructionLayout::HeightPairWithPhase,
        _ => return Err("expected idx3 or idx4".into()),
    };
    let frames: usize = frames.parse()?;
    let chunk: usize = chunk.parse()?;
    if frames == 0
        || chunk == 0
        || !matches!(storage.as_str(), "interleaved" | "planar")
        || !matches!(polling.as_str(), "eager" | "pressure")
    {
        return Err("invalid benchmark arguments".into());
    }
    let speakers = layout.speakers();
    // Synthesize one second once, outside the timed region. The LFE contains
    // a 47 Hz tone. Every other speaker has a distinct tone and slow envelope.
    let planar: Vec<Vec<_>> = speakers
        .iter()
        .enumerate()
        .map(|(slot, speaker)| {
            let hz = if *speaker == SpeakerRole::Lfe {
                47
            } else {
                179 + 71 * slot
            };
            (0..RATE)
                .map(|frame| {
                    let time = frame as f64 / RATE as f64;
                    let phase = slot as f64 / 7.0;
                    (0.09
                        * (TAU * hz as f64 * time + phase).sin()
                        * (0.7 + 0.3 * (TAU * (1 + slot % 4) as f64 * time + phase).cos()))
                        as f32
                })
                .collect()
        })
        .collect();
    let interleaved: Vec<f32> = (0..RATE)
        .flat_map(|frame| planar.iter().map(move |plane| plane[frame]))
        .collect();
    let config = PcmStreamConfig {
        channel_layout: layout,
        channel_order: None,
        sample_rate: RATE as u32,
        joc_layout,
        codec_rate: CodecRateProfile::Kbps1024,
        dialnorm: -24,
        line_drc: SelectedDrcProfile::None,
        rf_drc: SelectedDrcProfile::None,
    };
    let started = Instant::now();
    let mut session = PcmEncoderSession::new(config)?;
    let opened = Instant::now();
    let mut digest = Sha256::new();
    let mut end_called = false;
    let mut pushed = 0;
    let mut presented = 0;
    let mut interval_ms = Vec::new();
    let mut previous = None;
    let mut max_queue = 0;
    let mut max_buffered = 0;
    let mut max_pending_frames = 0;
    let mut first = None;
    let mut backpressure_events = 0;
    let mut packets = 0;
    'stream: loop {
        if pushed < frames {
            let at = pushed % RATE;
            let n = chunk.min(frames - pushed).min(RATE - at);
            let count = if storage == "planar" {
                let slices: Vec<_> = planar.iter().map(|p| &p[at..at + n]).collect();
                session.push_planar(&slices)?
            } else {
                session.push_interleaved(
                    &interleaved[at * speakers.len()..(at + n) * speakers.len()],
                )?
            };
            pushed += count;
            max_queue = max_queue.max(session.queued_aus());
            max_buffered = max_buffered.max(session.buffered_frames());
            max_pending_frames = max_pending_frames.max(pushed - presented);
            if count == 0 {
                backpressure_events += 1;
            }
            if polling == "pressure" && count != 0 && pushed < frames {
                continue;
            }
        } else if !end_called {
            session.finish()?;
            end_called = true;
        }
        loop {
            match session.pull()? {
                PullResult::AccessUnit(unit) => {
                    let now = Instant::now();
                    if !end_called {
                        if let Some(last) = previous {
                            interval_ms.push(now.duration_since(last).as_secs_f64() * 1000.0);
                        }
                        previous = Some(now);
                    }
                    first.get_or_insert((now, pushed, !end_called));
                    if unit.pts_samples != presented as u64
                        || unit.valid_samples == 0
                        || unit.skip_samples != if packets == 0 { 256 } else { 0 }
                    {
                        return Err("invalid AU presentation".into());
                    }
                    let expected_bytes = if profile == "idx3" { 4096 } else { 6656 };
                    if unit.bytes.len() != expected_bytes
                        || !unit.bytes.starts_with(&[0x0b, 0x77])
                        || (profile == "idx4" && !unit.bytes[2560..].starts_with(&[0x0b, 0x77]))
                    {
                        return Err("invalid access unit length or missing substream sync".into());
                    }
                    presented += unit.valid_samples as usize;
                    digest.update(&unit.bytes);
                    packets += 1;
                    if polling == "pressure" && !end_called {
                        break;
                    }
                }
                PullResult::Finished => break 'stream,
                PullResult::NeedInput if !end_called => break,
                PullResult::NeedInput => return Err("session requested input after finish".into()),
            }
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    if presented != frames || packets != (frames + 256).div_ceil(1536) {
        return Err("incorrect programme extent".into());
    }
    let (first, first_frames, before_eof) = first.ok_or("no access units delivered")?;
    let live_ms: f64 = interval_ms.iter().sum();
    let steady_multiple = (live_ms > 0.0).then(|| interval_ms.len() as f64 * 32.0 / live_ms);
    let latency = session.latency();
    interval_ms.sort_unstable_by(f64::total_cmp);
    let percentile = |percent: usize| {
        if interval_ms.is_empty() {
            None
        } else {
            Some(interval_ms[(interval_ms.len() * percent).div_ceil(100) - 1])
        }
    };
    println!(
        "{}",
        json!({
            "layout":layout.label(),"profile":profile,"total_kbps":if profile=="idx3"{1024}else{1664},
            "frames":frames,"chunk_frames":chunk,"storage":storage,"polling":polling,"aus":packets,
            "wall_seconds":elapsed,"audio_seconds":frames as f64/RATE as f64,
            "realtime_multiple":frames as f64/RATE as f64/elapsed,
            "steady_realtime_multiple":steady_multiple,
            "open_ms":opened.duration_since(started).as_secs_f64()*1000.0,
            "first_au_ms_from_open":first.duration_since(opened).as_secs_f64()*1000.0,
            "first_au_input_frames":first_frames,"first_au_before_finish":before_eof,
            "first_au_ready_input_frames":latency.first_au_produced_at_frames,
            "last_live_lookahead_frames":latency.last_live_lookahead_frames,
            "between_deliveries_ms_p50":percentile(50),"between_deliveries_ms_p95":percentile(95),
            "between_deliveries_ms_p99":percentile(99),"max_buffered_frames":max_buffered,
            "max_queued_aus":max_queue,"max_accepted_less_presented_frames":max_pending_frames,
            "backpressure_events":backpressure_events,"sha256":format!("{:x}",digest.finalize())
        })
    );
    Ok(())
}
