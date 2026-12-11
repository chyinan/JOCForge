// pattern: Imperative Shell
//! Standalone validator for the isolated-speaker PCM/ADM probes from make_fixed_speaker_adm.py.
//! Build with the product and independent decoder crates listed in the comparison report.

use std::{env, path::Path, thread};

fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(move || match args.as_slice() {
            [command, layout, pcm, adm, job] if command == "rows" => source_rows::compare_inputs(
                layout.parse().unwrap(),
                Path::new(pcm),
                Path::new(adm),
                Path::new(job),
            ),
            [command, pcm, adm] if command == "stream" => {
                metadata::compare_streams(Path::new(pcm), Path::new(adm))
            }
            _ => panic!("rows LAYOUT PCM.wav ADM.wav ADM-job.xml | stream PCM.ec3 ADM.ec3"),
        })
        .unwrap()
        .join()
        .unwrap();
}

mod source_rows {
    use jocforge_domain::{
        frontend::{
            channel_scene::{ChannelLayout, ChannelRoute},
            job_configuration::SelectedDrcProfile,
            object_control::build_selected_object_control52,
            selected_adm_graph::{SelectedTrackKind, parse_selected_adm_graph_for_pcm},
        },
        meter::prepared_job_identity::{
            PreparedInputResourceIdentity, PreparedJobInputIdentity, PreparedPcmProvenance,
        },
        timeline::{
            AdmSampleCount, FrontendCallbackIndex, pcm_programme_counts, programme_counts,
            source_for_callback,
        },
        transaction::{AttemptId, ProgrammeId},
    };
    use jocforge_io::pcm::{
        fixed_layout::{PcmReader, pcm_resource_sha256},
        frontend_pcm_source::read_frontend_pcm_callback,
        riff_pcm24::parse_selected_riff_pcm24,
    };
    use std::{
        fs::{self, File},
        path::Path,
        sync::Arc,
    };

    pub fn compare_inputs(layout: ChannelLayout, pcm_file: &Path, adm_file: &Path, job: &Path) {
        let mut pcm = PcmReader::wave(File::open(pcm_file).unwrap(), layout, None).unwrap();
        let bytes = fs::read(adm_file).unwrap();
        let adm = parse_selected_riff_pcm24(&bytes, None).unwrap();
        let count = AdmSampleCount::new(adm.total_samples()).unwrap();
        assert_eq!(pcm.frame_count().unwrap(), adm.total_samples());
        let chunks = adm.selected_adm_payloads().unwrap();
        let graph =
            parse_selected_adm_graph_for_pcm(chunks.axml(), chunks.chna(), adm.pcm_bits()).unwrap();
        let events = graph.admit_object_events(count).unwrap();
        let programme = ProgrammeId::new("fixed-speaker-comparison").unwrap();
        let prepared = jocforge_pipeline::meter_source_bridge::prepare_selected_adm_bwf_input(
            programme.clone(),
            &fs::read(job).unwrap(),
            &adm,
        )
        .unwrap();
        let adm = adm
            .with_adm_channel_projection(graph.bed_mix_sources(), graph.unused_file_channels())
            .unwrap();
        let adm_meter = jocforge_pipeline::meter_prepass::run_selected_meter_prepass(
            &prepared,
            &adm,
            AttemptId::new(1),
        )
        .unwrap();
        let adm_receipt = adm_meter.dependents().receipt();
        println!(
            "adm_lufs={} adm_peak_dbtp={}",
            f32::from_bits(adm_receipt.selected_lufs_word()),
            f32::from_bits(adm_receipt.true_peak_word())
        );

        let scene = pcm.scene().clone();
        let channels = scene.channels().len();
        let mut row_source = vec![None; usize::from(adm.channels())];
        let mut exact_controls = 0;
        for (slot, channel) in scene.channels().iter().enumerate() {
            let host = match channel.route() {
                ChannelRoute::DirectLfe => graph.receipt().direct_lfe_host().value(),
                ChannelRoute::Bed { role_id, .. } => {
                    let track = graph
                        .tracks()
                        .iter()
                        .find(|track| match track.kind() {
                            SelectedTrackKind::DirectSpeakersBed { bed_id, .. } => {
                                bed_id == role_id
                            }
                            SelectedTrackKind::Object { .. } => false,
                        })
                        .expect("bed role missing from ADM");
                    track.physical_host().value()
                }
                ChannelRoute::StaticObject { xyz, .. } => {
                    let event = events
                        .events()
                        .iter()
                        .find(|event| {
                            let coordinates = event
                                .control_event()
                                .authored_coordinates()
                                .map(Option::unwrap);
                            let [x, y, z] = coordinates;
                            [(x + 1.0) / 2.0, (1.0 - y) / 2.0, z].map(|v| v as f32) == xyz
                        })
                        .expect("fixed position missing from admitted ADM events");
                    let control = event.control_event();
                    assert_eq!(control.start_sample(), 0);
                    assert_eq!(control.duration_samples(), adm.total_samples());
                    let words = build_selected_object_control52(control.clone())
                        .unwrap()
                        .words();
                    exact_controls += usize::from(words[5..8] == xyz.map(f32::to_bits));
                    event.physical_host()
                }
            };
            assert!(row_source[usize::from(host)].replace(slot).is_none());
            println!("{} fixed_slot={slot} adm_row={host}", channel.speaker());
        }
        assert_eq!(row_source.iter().flatten().count(), channels);
        let provenance = PreparedPcmProvenance::new(
            scene,
            pcm.container(),
            pcm.format(),
            pcm.valid_bits(),
            adm.total_samples(),
        )
        .unwrap();
        let resource = PreparedInputResourceIdentity::new(
            pcm_resource_sha256(&mut File::open(pcm_file).unwrap()).unwrap(),
            pcm_file.metadata().unwrap().len(),
        );
        let identity = PreparedJobInputIdentity::for_pcm(
            resource,
            provenance,
            SelectedDrcProfile::FilmLight,
            SelectedDrcProfile::FilmLight,
        )
        .unwrap();
        let mut meter = jocforge_pipeline::channel_meter::fixed_layout_meter(
            programme,
            AttemptId::new(1),
            Arc::new(identity),
        )
        .unwrap();
        let mut samples = 0;
        let mut empty_words = 0;
        for callback in 0..adm.total_samples().div_ceil(1536) {
            let index = FrontendCallbackIndex::new(u32::try_from(callback).unwrap());
            let frame = read_frontend_pcm_callback(&adm, adm.source_sha256(), index).unwrap();
            let data = pcm.read_frames(1536).unwrap();
            assert_eq!(frame.first_sample().value(), samples);
            assert_eq!(frame.source_index(), source_for_callback(index));
            let frames = data.len() / channels;
            assert_eq!(frames as u64, frame.actual_samples().value());
            meter.push_interleaved(&data).unwrap();
            for (host, row) in frame.physical_pcm_rows().iter().enumerate() {
                for (time, &word) in row[..frames].iter().enumerate() {
                    match row_source[host] {
                        Some(slot) => assert_eq!(word, data[time * channels + slot].to_bits()),
                        None => {
                            assert_eq!(word, 0);
                            empty_words += 1;
                        }
                    }
                }
            }
            samples += frames as u64;
        }
        assert!(pcm.read_frames(1).unwrap().is_empty());
        assert_eq!(samples, adm.total_samples());
        let measured = meter.finish().unwrap();
        let receipt = measured.dependents().receipt();
        println!(
            "frames={samples} matching_source_words={} silent_fill_words={empty_words} exact_control_xyz={exact_controls}/{} lufs={} peak_dbtp={}",
            samples * channels as u64,
            events.events().len(),
            f32::from_bits(receipt.selected_lufs_word()),
            f32::from_bits(receipt.true_peak_word())
        );
        println!(
            "adm_clock={:?} pcm_clock={:?}",
            programme_counts(count).unwrap().as_tuple(),
            pcm_programme_counts(count).unwrap().as_tuple()
        );
    }
}

mod metadata {
    use openjoc_eac3::{
        AccessUnitIndex, SyncframeIndexEntry, group_access_units, index_syncframes, parse_bsi,
        parse_joc_access_unit,
    };
    use openjoc_joc::{
        JocObjectFrame, JocPayloadData, decode_full_coefficients, decode_sparse_coefficients,
        dequantize, parse_joc_payload,
    };
    use openjoc_oamd::{
        OamdElement, OamdParseProfile, ObjectClass, StandardPositionBits,
        parse_oamd_payload_with_profile,
    };
    use std::{
        collections::{BTreeMap, BTreeSet},
        fs,
        path::Path,
    };

    fn positions(body: &[u8]) -> Vec<Vec<(bool, StandardPositionBits)>> {
        let metadata = parse_oamd_payload_with_profile(
            body,
            Default::default(),
            OamdParseProfile::ObservedVendorCompat,
            11,
        )
        .unwrap();
        for element in metadata.elements {
            if let OamdElement::Objects(element) = element.element {
                assert_eq!(element.objects.len(), metadata.object_classes.len());
                return element
                    .objects
                    .iter()
                    .zip(metadata.object_classes)
                    .filter(|(_, class)| *class == ObjectClass::Dynamic)
                    .map(|(updates, _)| {
                        updates
                            .iter()
                            .map(|update| (update.active, update.render.standard_position))
                            .collect()
                    })
                    .collect();
            }
        }
        panic!("missing OAMD object element");
    }

    fn coefficients(object: &JocObjectFrame, channels: u8) -> Vec<Vec<Vec<f64>>> {
        object
            .data_points
            .iter()
            .map(|point| {
                let mode = object.quant_mode.unwrap();
                let matrix = match &point.payload {
                    JocPayloadData::Full { matrix_symbols } => decode_full_coefficients(
                        mode,
                        &matrix_symbols
                            .iter()
                            .map(|channel| channel.iter().map(|value| value.symbol).collect())
                            .collect::<Vec<_>>(),
                    )
                    .unwrap(),
                    JocPayloadData::Sparse {
                        initial_channel,
                        channel_deltas,
                        vector_symbols,
                    } => decode_sparse_coefficients(
                        channels,
                        mode,
                        *initial_channel,
                        &channel_deltas
                            .iter()
                            .map(|value| value.symbol)
                            .collect::<Vec<_>>(),
                        &vector_symbols
                            .iter()
                            .map(|value| value.symbol)
                            .collect::<Vec<_>>(),
                    )
                    .unwrap(),
                };
                matrix
                    .iter()
                    .map(|channel| {
                        channel
                            .iter()
                            .map(|&value| dequantize(value, mode).unwrap())
                            .collect()
                    })
                    .collect()
            })
            .collect()
    }

    struct Stream {
        bytes: Vec<u8>,
        frames: Vec<SyncframeIndexEntry>,
        aus: Vec<AccessUnitIndex>,
    }
    impl Stream {
        fn read(path: &Path) -> Self {
            let bytes = fs::read(path).unwrap();
            let frames = index_syncframes(&bytes).unwrap();
            let aus = group_access_units(&frames).unwrap();
            Self { bytes, frames, aus }
        }
        fn au(&self, unit: AccessUnitIndex) -> &[u8] {
            let last = self.frames[unit.first_frame + unit.frame_count - 1];
            &self.bytes[self.frames[unit.first_frame].offset..last.offset + last.header.frame_size]
        }
    }

    pub fn compare_streams(pcm: &Path, adm: &Path) {
        let streams = [Stream::read(pcm), Stream::read(adm)];
        let common = streams[0].aus.len().min(streams[1].aus.len());
        let mut same_au = 0;
        let mut body_counts: BTreeMap<u64, (usize, usize)> = BTreeMap::new();
        let mut dialnorm: [BTreeSet<u8>; 2] = Default::default();
        let mut position_matches = BTreeMap::new();
        let mut position_aus = 0;
        let mut unordered_position_aus = 0;
        let mut same_matrix = 0;
        let mut total_matrices = 0;
        let mut comparable_values = 0;
        let mut different_values = 0;
        let mut incompatible_shapes = 0;
        let mut coefficient_peak_delta = 0.0_f64;
        for au_index in 0..common {
            let [pcm_stream, adm_stream] = &streams;
            let [pcm_unit, adm_unit] = [pcm_stream.aus[au_index], adm_stream.aus[au_index]];
            assert_eq!(
                (pcm_unit.samples, pcm_unit.sample_rate, pcm_unit.frame_count),
                (adm_unit.samples, adm_unit.sample_rate, adm_unit.frame_count)
            );
            same_au += usize::from(pcm_stream.au(pcm_unit) == adm_stream.au(adm_unit));
            let [pcm_payloads, adm_payloads] = std::array::from_fn(|i| {
                let stream = &streams[i];
                let unit = stream.aus[au_index];
                let bsi = parse_bsi(stream.au(unit)).unwrap();
                dialnorm[i].insert(bsi.dialnorm);
                parse_joc_access_unit(&stream.bytes, &stream.frames, unit)
                    .unwrap()
                    .unwrap()
            });
            let bodies = |metadata: openjoc_eac3::ParsedJocAccessUnit| {
                let mut result = BTreeMap::new();
                for payload in metadata.emdf.payloads {
                    assert!(result.insert(payload.id, payload.data).is_none());
                }
                result
            };
            let (pcm_payloads, adm_payloads) = (bodies(pcm_payloads), bodies(adm_payloads));
            assert_eq!(
                pcm_payloads.keys().collect::<Vec<_>>(),
                adm_payloads.keys().collect::<Vec<_>>()
            );
            for (id, body) in &pcm_payloads {
                let counts = body_counts.entry(*id).or_default();
                counts.0 += usize::from(body == &adm_payloads[id]);
                counts.1 += 1;
            }
            let pcm_positions = positions(&pcm_payloads[&11]);
            let adm_positions = positions(&adm_payloads[&11]);
            assert_eq!(pcm_positions.len(), adm_positions.len());
            position_aus += usize::from(pcm_positions == adm_positions);
            let active_points = |slots: &[Vec<(bool, StandardPositionBits)>]| {
                let mut points = Vec::new();
                for updates in slots {
                    assert_eq!(
                        updates.len(),
                        1,
                        "this A/B expects a single update per slot and AU"
                    );
                    let (active, p) = updates[0];
                    if active {
                        points.push((p.x, p.y, p.z));
                    }
                }
                points.sort_unstable();
                points
            };
            unordered_position_aus +=
                usize::from(active_points(&pcm_positions) == active_points(&adm_positions));
            for (slot, (pcm_updates, adm_updates)) in
                pcm_positions.iter().zip(&adm_positions).enumerate()
            {
                for ((pcm_active, pcm_point), (adm_active, adm_point)) in
                    pcm_updates.iter().zip(adm_updates)
                {
                    assert_eq!(pcm_active, adm_active);
                    let count = position_matches.entry(slot + 1).or_insert((0, 0));
                    if *pcm_active {
                        count.0 += usize::from(pcm_point == adm_point);
                        count.1 += 1;
                    }
                }
                assert_eq!(pcm_updates.len(), adm_updates.len());
            }
            let (pcm_joc, adm_joc) = (
                parse_joc_payload(&pcm_payloads[&14]).unwrap(),
                parse_joc_payload(&adm_payloads[&14]).unwrap(),
            );
            assert_eq!(pcm_joc.header, adm_joc.header);
            for (pcm_object, adm_object) in pcm_joc.objects.iter().zip(&adm_joc.objects) {
                let (pcm_coefficients, adm_coefficients) = (
                    coefficients(pcm_object, pcm_joc.header.channel_count),
                    coefficients(adm_object, adm_joc.header.channel_count),
                );
                same_matrix += usize::from(pcm_coefficients == adm_coefficients);
                total_matrices += 1;
                if pcm_coefficients.len() != adm_coefficients.len()
                    || pcm_coefficients
                        .iter()
                        .zip(&adm_coefficients)
                        .any(|(a, b)| {
                            a.len() != b.len() || a.iter().zip(b).any(|(a, b)| a.len() != b.len())
                        })
                {
                    incompatible_shapes += 1;
                    continue;
                }
                for (x, y) in pcm_coefficients
                    .iter()
                    .flatten()
                    .flatten()
                    .zip(adm_coefficients.iter().flatten().flatten())
                {
                    comparable_values += 1;
                    different_values += usize::from(x != y);
                    coefficient_peak_delta = coefficient_peak_delta.max((x - y).abs());
                }
            }
        }
        println!(
            "pcm_aus={} adm_aus={} common={common} full_au_matches={same_au} bodies_equal_total={body_counts:?} dialnorm_pcm_adm={dialnorm:?}",
            streams[0].aus.len(),
            streams[1].aus.len()
        );
        println!(
            "all_positions_equal_aus={position_aus} unordered_positions_equal_aus={unordered_position_aus} per_active_slot_equal_total={position_matches:?}"
        );
        println!(
            "coefficient_point_sets_equal={same_matrix}/{total_matrices} incompatible_shapes={incompatible_shapes} differing_coefficients={different_values}/{comparable_values} maximum_absolute_delta={coefficient_peak_delta:.6}"
        );
    }
}
