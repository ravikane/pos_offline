import { ChangeEvent, useState } from "react";
import { api, SyncStatus } from "../api";
import { useApp } from "../App";
import { dateTime } from "../money";

export default function SettingsScreen(props: { sync: SyncStatus | null; onSync: (s: SyncStatus) => void }) {
  const { settings, setSettings, notify, fail } = useApp();
  const [form, setForm] = useState({
    shopName: settings.shopName,
    shopAddress: settings.shopAddress,
    taxId: settings.taxId,
    receiptPrefix: settings.receiptPrefix,
    receiptFooter: settings.receiptFooter,
    currencySymbol: settings.currencySymbol,
    taxLabel: settings.taxLabel,
    tax: String(settings.taxRateBp / 100),
    serverUrl: settings.serverUrl,
  });
  const [taxInclusive, setTaxInclusive] = useState(settings.taxInclusive);
  const [syncing, setSyncing] = useState(false);
  const set = (k: keyof typeof form) => (e: ChangeEvent<HTMLInputElement>) => setForm({ ...form, [k]: e.target.value });

  async function save() {
    const tax = parseFloat(form.tax || "0");
    if (isNaN(tax)) return notify("Tax must be a number, e.g. 5", "error");
    try {
      const s = await api.saveSettings({
        shopName: form.shopName,
        shopAddress: form.shopAddress,
        taxId: form.taxId,
        receiptPrefix: form.receiptPrefix,
        receiptFooter: form.receiptFooter,
        currencySymbol: form.currencySymbol,
        taxLabel: form.taxLabel,
        taxRateBp: Math.round(tax * 100),
        taxInclusive,
        serverUrl: form.serverUrl,
      });
      setSettings(s);
      api.syncStatus().then(props.onSync).catch(() => {});
      notify("Settings saved");
    } catch (e) {
      fail(e);
    }
  }

  async function syncNow() {
    setSyncing(true);
    try {
      const s = await api.syncNow();
      props.onSync(s);
      notify("Everything is synced");
    } catch (e) {
      fail(e);
      api.syncStatus().then(props.onSync).catch(() => {});
    } finally {
      setSyncing(false);
    }
  }

  async function backup() {
    try {
      const path = await api.backupNow();
      notify(`Backup saved: ${path}`);
    } catch (e) {
      fail(e);
    }
  }

  const s = props.sync;
  return (
    <div className="split">
      <section className="panel">
        <h2>Shop and receipt</h2>
        <div className="form">
          <label className="field">
            Shop name
            <input value={form.shopName} onChange={set("shopName")} />
          </label>
          <label className="field">
            Address (printed on receipts)
            <input value={form.shopAddress} onChange={set("shopAddress")} />
          </label>
          <label className="field">
            Tax ID
            <input value={form.taxId} onChange={set("taxId")} />
          </label>
          <div className="two">
            <label className="field">
              Till prefix
              <input value={form.receiptPrefix} onChange={set("receiptPrefix")} />
            </label>
            <label className="field">
              Currency symbol ({settings.currencyDecimals === 0 ? "whole units" : `${settings.currencyDecimals} decimals`})
              <input value={form.currencySymbol} onChange={set("currencySymbol")} />
            </label>
          </div>
          <div className="two">
            <label className="field">
              Tax name on receipt
              <input value={form.taxLabel} onChange={set("taxLabel")} />
            </label>
            <label className="field">
              Tax % (0 to turn off)
              <input value={form.tax} inputMode="decimal" onChange={set("tax")} />
            </label>
          </div>
          <label className="check field-check">
            <input type="checkbox" checked={taxInclusive} onChange={(e) => setTaxInclusive(e.target.checked)} />
            Shelf prices already include tax (untick to add tax at the till)
          </label>
          <label className="field">
            Receipt footer
            <input value={form.receiptFooter} onChange={set("receiptFooter")} />
          </label>
          <label className="field">
            Sync server URL (leave empty to stay fully offline)
            <input value={form.serverUrl} placeholder="http://192.168.1.10:8787/sync" onChange={set("serverUrl")} />
          </label>
          <button className="primary" onClick={save}>
            Save settings
          </button>
        </div>
      </section>

      <section className="panel">
        <h2>Sync</h2>
        {s && (
          <dl className="facts">
            <dt>Server</dt>
            <dd>{s.serverUrl || "Not set — data stays on this computer"}</dd>
            <dt>Waiting to send</dt>
            <dd>{s.pending}</dd>
            <dt>Sent so far</dt>
            <dd>{s.sent}</dd>
            <dt>Last success</dt>
            <dd>{s.lastSuccessAt ? dateTime(s.lastSuccessAt) : "Never"}</dd>
            {s.lastError && (
              <>
                <dt>Last error</dt>
                <dd className="bad">{s.lastError}</dd>
              </>
            )}
          </dl>
        )}
        <p className="muted small">
          The app tries to sync every 20 seconds. Selling never waits for it: if the internet is down, changes queue up and
          go out later.
        </p>
        <button disabled={syncing || !s?.serverUrl} onClick={syncNow}>
          {syncing ? "Syncing…" : "Sync now"}
        </button>

        <h2 className="gap">Backup</h2>
        <p className="muted small">
          A backup copy is saved automatically every time a shift closes (newest 30 kept). Copy the backups folder to a USB
          drive now and then.
        </p>
        <button onClick={backup}>Back up now</button>

        <h2 className="gap">This till</h2>
        <dl className="facts">
          <dt>Device ID</dt>
          <dd className="mono small">{settings.deviceId}</dd>
        </dl>
      </section>
    </div>
  );
}
