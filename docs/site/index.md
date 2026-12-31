![JOCForge](assets/jocforge-logo.png){ .jocforge-logo }

# JOCForge

Encode 48 kHz ADM BWF masters or fixed-speaker multichannel PCM into E-AC-3 JOC soundtracks. ADM BWF supplies bed channels and moving object metadata. With `encode-pcm`, WAVE and interleaved raw PCM use fixed speaker positions in supported input layouts up to 9.1.6. The input layout and output JOC profile are selected independently.

[Quick start](quick-start.md){ .md-button .md-button--primary }
[Install from crates.io](crates-io.md){ .md-button }
[Python API](python-api.md){ .md-button }
[View source](https://github.com/chyinan/JOCForge/tree/main){ .md-button }

Use the CLI, [Rust API](crates-io.md#add-the-library), native [C PCM streaming API](https://github.com/chyinan/JOCForge/blob/main/crates/jocforge-capi/include/jocforge_pcm.h), or the [Python API](python-api.md) for in-process NumPy PCM encoding and ADM/PCM file jobs.

<div class="grid cards" markdown>

-   :material-speaker-multiple: **[Layouts and objects](layouts.md)**

    Choose a layout, bitrate and coded object count.

-   :material-waveform: **[Substreams and signalling](substreams.md)**

    Assign LFE, split blocks and select the EMDF carriage.

-   :material-file-music: **[Output containers](containers.md)**

    Write CMAF fragments or remux EC3 into MKA or MP4.

-   :material-tune: **[XML jobs and loudness](jobs.md)**

    Set render times, silence, DRC and loudness metering.

</div>
