// Keeps one native-messaging port to MeetingBar open while a Meet tab is in
// a call, and forwards that call's state. Closing the port (no call left)
// ends the MeetingBar host process, which then reports "no call".
"use strict";

const HOST = "io.github.mzc6101.meetingbar";
const calls = new Map(); // tab id -> state
let port = null;

function forward() {
  const call = [...calls.values()].find((s) => s.in_call);
  if (!call) {
    if (port) {
      port.postMessage({ in_call: false });
      port.disconnect();
      port = null;
    }
    return;
  }
  if (!port) {
    port = chrome.runtime.connectNative(HOST);
    port.onDisconnect.addListener(() => {
      port = null;
    });
  }
  port.postMessage(call);
}

chrome.runtime.onMessage.addListener((message, sender) => {
  if (sender.tab === undefined) return;
  if (message.in_call) calls.set(sender.tab.id, message);
  else calls.delete(sender.tab.id);
  forward();
});

chrome.tabs.onRemoved.addListener((tabId) => {
  if (calls.delete(tabId)) forward();
});
