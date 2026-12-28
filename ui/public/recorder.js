// Hands microphone samples to the page, on the audio thread.
registerProcessor("openbot-recorder", class extends AudioWorkletProcessor {
  process(inputs) {
    const channel = inputs[0][0];
    if (channel) this.port.postMessage(channel.slice(0));
    return true;
  }
});
