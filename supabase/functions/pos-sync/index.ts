// Offline POS sync endpoint (Supabase Edge Function "pos-sync").
//
//   POST ?key=...  { deviceId, events: [...] }  -> stores events, updates shared stock
//   GET  ?key=...                                -> { products: [...] } with shop-wide stock
//
// Needs: tables/functions from supabase/01_setup.sql and 02_shared_stock.sql,
// the secret POS_SYNC_KEY, and "Verify JWT" switched off for this function.
import { createClient } from "npm:@supabase/supabase-js@2";

const url = Deno.env.get("SUPABASE_URL")!;
const secretKeys = Deno.env.get("SUPABASE_SECRET_KEYS");
const adminKey = secretKeys ? JSON.parse(secretKeys)["default"] : Deno.env.get("SUPABASE_SERVICE_ROLE_KEY")!;
const supabase = createClient(url, adminKey);

// Tolerate stray spaces or quotes that sneak in when pasting the secret.
const SYNC_KEY = (Deno.env.get("POS_SYNC_KEY") ?? "").trim().replace(/^["']+|["']+$/g, "");

function reply(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
}

Deno.serve(async (req) => {
  const key = (new URL(req.url).searchParams.get("key") ?? "").trim();
  if (!SYNC_KEY) return reply({ error: "Server has no POS_SYNC_KEY secret (Edge Functions → Secrets)" }, 500);
  if (key !== SYNC_KEY) return reply({ error: "Wrong key" }, 401);

  // Download: the shared product list with shop-wide stock
  if (req.method === "GET") {
    const { data, error } = await supabase
      .from("pos_products")
      .select("id, barcode, name, price, stock, category, active")
      .order("name");
    if (error) return reply({ error: error.message }, 500);
    return reply({ products: data });
  }

  if (req.method !== "POST") return reply({ error: "Use GET or POST" }, 405);

  // Upload: store events and apply them to the shared stock (each one exactly once)
  let body: any;
  try {
    body = await req.json();
  } catch {
    return reply({ error: "Invalid JSON" }, 400);
  }
  if (!body?.deviceId || !Array.isArray(body.events)) {
    return reply({ error: "Expected { deviceId, events: [] }" }, 400);
  }
  const { data, error } = await supabase.rpc("apply_pos_events", {
    p_device: String(body.deviceId),
    p_events: body.events,
  });
  if (error) return reply({ error: error.message }, 500);
  return reply({ ok: true, received: body.events.length, applied: data });
});
