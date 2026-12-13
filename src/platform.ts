// The same React code runs on desktop and Android. A few things differ:
// phones have a camera but usually no keyboard, and Android's web view can't print.
export const isMobile = /Android|iPhone|iPad|iPod/i.test(navigator.userAgent);
export const canPrint = !isMobile;
