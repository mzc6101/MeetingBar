// Reports this tab's Meet call (code, mute, camera) to background.js, which
// forwards it to the MeetingBar app. Reads Meet's own toolbar buttons: the
// microphone and camera toggles carry data-is-muted ("true" = off) and an
// English aria-label naming them; the call has a "Leave call" button.
"use strict";

const CODE = /^\/([a-z]{3}-[a-z]{4}-[a-z]{3})(?:$|[/?#])/;

function isOff(kind) {
  for (const button of document.querySelectorAll("[data-is-muted]")) {
    const label = (button.getAttribute("aria-label") || "").toLowerCase();
    if (label.includes(kind)) return button.getAttribute("data-is-muted") === "true";
  }
  return null;
}

function state() {
  const code = (location.pathname.match(CODE) || [])[1];
  const inCall = document.querySelector('[aria-label*="leave call" i]') !== null;
  const muted = isOff("microphone");
  if (!code || !inCall || muted === null) return { in_call: false };
  return { in_call: true, code, muted, camera_on: isOff("camera") === false };
}

let current = { in_call: false };
let timer = 0;

function send(message) {
  chrome.runtime.sendMessage(message).catch(() => {});
}

function report() {
  const next = state();
  if (JSON.stringify(next) === JSON.stringify(current)) return;
  current = next;
  send(next);
}

new MutationObserver(() => {
  clearTimeout(timer);
  timer = setTimeout(report, 200);
}).observe(document.documentElement, {
  subtree: true,
  childList: true,
  attributes: true,
  attributeFilter: ["data-is-muted", "aria-label"],
});

// Re-send while in a call, in case the background worker restarted.
setInterval(() => current.in_call && send(current), 20000);
addEventListener("pagehide", () => send({ in_call: false }));
report();
