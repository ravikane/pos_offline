// A tiny sync server for testing the POS outbox. No dependencies.
//
//   node sync-server/server.js            (listens on port 8787)
//   PORT=9000 node sync-server/server.js
//
// In the POS, set Settings → Sync server URL to http://<this computer's IP>:8787/sync
// Open http://localhost:8787/ in a browser to see what has arrived.
//
// Events are appended to sync-server/data/events.jsonl. Each event is stored once,
// keyed by deviceId + event id, so repeated sends after a lost reply are harmless.

import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const PORT = Number(process.env.PORT || 8787);
const dir = path.join(path.dirname(fileURLToPath(import.meta.url)), "data");
const file = path.join(dir, "events.jsonl");
fs.mkdirSync(dir, { recursive: true });

const seen = new Set();
const events = [];
if (fs.existsSync(file)) {
  for (const line of fs.readFileSync(file, "utf8").split("\n")) {
    if (!line.trim()) continue;
    const e = JSON.parse(line);
    seen.add(`${e.deviceId}:${e.id}`);
    events.push(e);
  }
}

function summary() {
  const devices = {};
  for (const e of events) {
    const d = (devices[e.deviceId] ??= { events: 0, sales: 0, refunds: 0, netSales: 0, lastEventAt: null });
    d.events++;
    d.lastEventAt = e.createdAt;
    if (e.entity === "sale") {
      d.sales++;
      d.netSales += e.payload.total;
    }
    if (e.entity === "refund") {
      d.refunds++;
      d.netSales += e.payload.total; // refund totals are negative
    }
  }
  for (const d of Object.values(devices)) d.netSalesBaht = (d.netSales / 100).toFixed(2);
  return { totalEvents: events.length, devices, latest: events.slice(-10).reverse().map(({ deviceId, id, entity, createdAt }) => ({ deviceId, id, entity, createdAt })) };
}

function send(res, status, body) {
  res.writeHead(status, { "Content-Type": "application/json" });
  res.end(JSON.stringify(body, null, 2));
}

http
  .createServer((req, res) => {
    if (req.method === "GET") return send(res, 200, summary());
    if (req.method !== "POST" || !req.url.startsWith("/sync")) return send(res, 404, { error: "POST /sync" });

    let raw = "";
    req.on("data", (c) => {
      raw += c;
      if (raw.length > 20_000_000) req.destroy();
    });
    req.on("end", () => {
      let body;
      try {
        body = JSON.parse(raw);
      } catch {
        return send(res, 400, { error: "Invalid JSON" });
      }
      if (!body.deviceId || !Array.isArray(body.events)) return send(res, 400, { error: "Expected { deviceId, events: [] }" });

      let stored = 0;
      const lines = [];
      for (const e of body.events) {
        const key = `${body.deviceId}:${e.id}`;
        if (seen.has(key)) continue;
        seen.add(key);
        const rec = { deviceId: body.deviceId, ...e, receivedAt: new Date().toISOString() };
        events.push(rec);
        lines.push(JSON.stringify(rec));
        stored++;
      }
      if (lines.length) fs.appendFileSync(file, lines.join("\n") + "\n");
      console.log(`${new Date().toLocaleTimeString()}  ${body.deviceId.slice(0, 8)}  received ${body.events.length}, new ${stored}`);
      send(res, 200, { ok: true, received: body.events.length, stored });
    });
  })
  .listen(PORT, () => console.log(`Sync server on http://localhost:${PORT}  (POS URL: http://<this-ip>:${PORT}/sync)`));
