// pattern: Imperative Shell
//! Native C host entry points for the streaming PCM encoder.

#[cfg(not(target_arch = "wasm32"))]
mod pcm_host;
