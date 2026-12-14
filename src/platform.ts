import { useEffect, useState } from "react";

// The same React code runs on desktop and Android. A few things differ:
// phones have a camera but usually no keyboard, and Android has no print dialog,
// so receipts go straight to a Bluetooth printer instead.
export const isMobile = /Android|iPhone|iPad|iPod/i.test(navigator.userAgent);
export const isAndroid = /Android/i.test(navigator.userAgent);

/** true on phone-sized screens (same breakpoint as the CSS). */
export function useNarrow(): boolean {
  const query = "(max-width: 900px)";
  const [narrow, setNarrow] = useState(() => window.matchMedia(query).matches);
  useEffect(() => {
    const mq = window.matchMedia(query);
    const onChange = () => setNarrow(mq.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);
  return narrow;
}
