/** Critically damped spring animations */

export function springTo(get, set, target, opts) {
  const response = (opts && opts.response) || 0.35;
  const damping = (opts && opts.damping) != null ? opts.damping : 1.0;
  let velocity = (opts && opts.velocity) || 0;
  const onDone = opts && opts.onDone;
  const omega = (2 * Math.PI) / Math.max(0.08, response);
  const zeta = damping;
  let last = performance.now();
  let raf = 0;
  let cancelled = false;

  function frame(now) {
    if (cancelled) return;
    const dt = Math.min(0.032, (now - last) / 1000) || 0.016;
    last = now;
    let x = get();
    const accel = -2 * zeta * omega * velocity - omega * omega * (x - target);
    velocity += accel * dt;
    x += velocity * dt;
    set(x);
    if (Math.abs(velocity) < 0.02 && Math.abs(x - target) < 0.0015) {
      set(target);
      if (onDone) onDone();
      return;
    }
    raf = requestAnimationFrame(frame);
  }
  raf = requestAnimationFrame(frame);
  return {
    cancel() {
      cancelled = true;
      if (raf) cancelAnimationFrame(raf);
    },
    getVelocity() {
      return velocity;
    },
  };
}

export function multiSpring(specs, onDone) {
  let remaining = specs.length;
  const handles = specs.map((s) =>
    springTo(s.get, s.set, s.target, {
      response: s.response,
      damping: s.damping,
      velocity: s.velocity,
      onDone() {
        remaining -= 1;
        if (remaining <= 0 && onDone) onDone();
      },
    })
  );
  return {
    cancel() {
      handles.forEach((h) => h.cancel());
    },
  };
}
