/**
 * Minimal Web Audio synthesizer for a calm two-tone "Ting Ning..." prayer chime.
 * Uses zero external audio files and releases resources immediately when stopped.
 */
class TingNingChimePlayer {
  private ctx: AudioContext | null = null;
  private activeNodes: AudioNode[] = [];
  private stopTimer: number | null = null;

  public play(): void {
    this.stop();

    const AudioCtx =
      window.AudioContext ??
      (window as unknown as { webkitAudioContext?: typeof AudioContext })
        .webkitAudioContext;
    if (!AudioCtx) {
      return;
    }

    const ctx = new AudioCtx();
    this.ctx = ctx;

    const now = ctx.currentTime;
    // Note 1: "Ting" (E5 = 659.25 Hz)
    this.scheduleBellTone(ctx, 659.25, now, 0.95, 0.22);
    // Note 2: "Ning..." (C5 = 523.25 Hz)
    this.scheduleBellTone(ctx, 523.25, now + 0.38, 1.45, 0.24);

    this.stopTimer = window.setTimeout(() => {
      this.stop();
    }, 2100);
  }

  public stop(): void {
    if (this.stopTimer !== null) {
      window.clearTimeout(this.stopTimer);
      this.stopTimer = null;
    }

    for (const node of this.activeNodes) {
      try {
        if ("stop" in node && typeof (node as OscillatorNode).stop === "function") {
          (node as OscillatorNode).stop();
        }
        node.disconnect();
      } catch {
        // Ignore already-stopped oscillators.
      }
    }
    this.activeNodes = [];

    if (this.ctx) {
      const toClose = this.ctx;
      this.ctx = null;
      void toClose.close().catch(() => {});
    }
  }

  private scheduleBellTone(
    ctx: AudioContext,
    frequency: number,
    startTime: number,
    duration: number,
    peakGain: number,
  ): void {
    const osc = ctx.createOscillator();
    const overtone = ctx.createOscillator();
    const gain = ctx.createGain();
    const overtoneGain = ctx.createGain();

    osc.type = "sine";
    osc.frequency.setValueAtTime(frequency, startTime);

    // Subtle 2x harmonic gives a soft bell-like "Ting Ning" timbre.
    overtone.type = "sine";
    overtone.frequency.setValueAtTime(frequency * 2, startTime);
    overtoneGain.gain.setValueAtTime(0.18, startTime);

    gain.gain.setValueAtTime(0.0001, startTime);
    gain.gain.exponentialRampToValueAtTime(peakGain, startTime + 0.018);
    gain.gain.exponentialRampToValueAtTime(0.0001, startTime + duration);

    osc.connect(gain);
    overtone.connect(overtoneGain);
    overtoneGain.connect(gain);
    gain.connect(ctx.destination);

    osc.start(startTime);
    overtone.start(startTime);
    osc.stop(startTime + duration + 0.02);
    overtone.stop(startTime + duration + 0.02);

    this.activeNodes.push(osc, overtone, overtoneGain, gain);
  }
}

const chimePlayer = new TingNingChimePlayer();

export function playTingNingChime(): void {
  chimePlayer.play();
}

export function stopAzanAudio(): void {
  chimePlayer.stop();
}
