import { createContext, ReactNode, useCallback, useContext, useEffect, useState } from "react";
import { api, errorText, Sale, Settings, Shift, ShiftReport, SyncStatus } from "./api";
import { Receipt, ShiftReportView } from "./components";
import { configureMoney } from "./money";
import { isAndroid } from "./platform";
import { printReportBt, printSaleBt } from "./printer";
import SellScreen from "./screens/SellScreen";
import SalesScreen from "./screens/SalesScreen";
import ProductsScreen from "./screens/ProductsScreen";
import ShiftScreen from "./screens/ShiftScreen";
import SettingsScreen from "./screens/SettingsScreen";

type Tab = "sell" | "receipts" | "products" | "shift" | "settings";
const TABS: { id: Tab; label: string; key: string }[] = [
  { id: "sell", label: "Sell", key: "F1" },
  { id: "receipts", label: "Receipts", key: "F2" },
  { id: "products", label: "Products", key: "F3" },
  { id: "shift", label: "Shift", key: "F4" },
  { id: "settings", label: "Settings", key: "F5" },
];

interface Toast {
  id: number;
  text: string;
  kind: "ok" | "error";
}

export interface AppCtx {
  settings: Settings;
  shift: Shift | null;
  refreshShift: () => Promise<void>;
  setSettings: (s: Settings) => void;
  notify: (text: string, kind?: "ok" | "error") => void;
  fail: (e: unknown) => void;
  /** Desktop: opens the print dialog. Android: sends to the Bluetooth printer. */
  printSale: (sale: Sale, reprint?: boolean) => void;
  printReport: (report: ShiftReport) => void;
  goTo: (tab: Tab) => void;
  refreshSync: () => void;
  /** Changes whenever new stock arrives from the server; screens reload on change. */
  catalogStamp: string | null;
}

const Ctx = createContext<AppCtx | null>(null);
export function useApp(): AppCtx {
  const c = useContext(Ctx);
  if (!c) throw new Error("useApp outside provider");
  return c;
}

export default function App() {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [shift, setShift] = useState<Shift | null>(null);
  const [tab, setTab] = useState<Tab>("sell");
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [printNode, setPrintNode] = useState<ReactNode>(null);
  const [sync, setSync] = useState<SyncStatus | null>(null);
  const [bootError, setBootError] = useState<string | null>(null);

  const notify = useCallback((text: string, kind: "ok" | "error" = "ok") => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t, { id, text, kind }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), kind === "error" ? 5000 : 2500);
  }, []);
  const fail = useCallback((e: unknown) => notify(errorText(e), "error"), [notify]);

  const refreshShift = useCallback(async () => {
    setShift(await api.currentShift());
  }, []);
  const refreshSync = useCallback(() => {
    api.syncStatus().then(setSync).catch(() => {});
  }, []);

  useEffect(() => {
    Promise.all([api.getSettings(), api.currentShift()])
      .then(([s, sh]) => {
        configureMoney(s);
        setSettings(s);
        setShift(sh);
        if (!sh) setTab("shift");
      })
      .catch((e) => setBootError(errorText(e)));
    refreshSync();
    const t = setInterval(refreshSync, 10_000);
    return () => clearInterval(t);
  }, [refreshSync]);

  // Function keys switch screens, like most POS systems.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = TABS.find((x) => x.key === e.key);
      if (t && !document.querySelector(".modal")) {
        e.preventDefault();
        setTab(t.id);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // Render the printout first, then open the print dialog.
  useEffect(() => {
    if (printNode === null) return;
    const t = setTimeout(() => {
      window.print();
      setPrintNode(null);
    }, 50);
    return () => clearTimeout(t);
  }, [printNode]);

  if (bootError) return <div className="boot">Could not open the database: {bootError}</div>;
  if (!settings) return <div className="boot">Starting…</div>;

  const ctx: AppCtx = {
    settings,
    shift,
    refreshShift,
    setSettings: (s: Settings) => {
      configureMoney(s);
      setSettings(s);
    },
    notify,
    fail,
    printSale: (sale, reprint = false) => {
      if (isAndroid) {
        printSaleBt(sale, settings, reprint).then(() => notify("Printed"), fail);
      } else {
        setPrintNode(<Receipt sale={sale} settings={settings} reprint={reprint} />);
      }
    },
    printReport: (report) => {
      if (isAndroid) {
        printReportBt(report, settings.shopName).then(() => notify("Printed"), fail);
      } else {
        setPrintNode(<ShiftReportView report={report} shopName={settings.shopName} />);
      }
    },
    goTo: setTab,
    refreshSync,
    catalogStamp: sync?.lastPullAt ?? null,
  };

  return (
    <Ctx.Provider value={ctx}>
      <div className="app no-print">
        <header className="topbar">
          <div className="brand">{settings.shopName}</div>
          <nav>
            {TABS.map((t) => (
              <button key={t.id} className={"tab" + (tab === t.id ? " active" : "")} onClick={() => setTab(t.id)}>
                {t.label} <kbd>{t.key}</kbd>
              </button>
            ))}
          </nav>
          <div className="status">
            <span className={"pill " + (shift ? "ok" : "warn")}>{shift ? `Shift: ${shift.cashier}` : "No shift open"}</span>
            <SyncPill sync={sync} onClick={() => setTab("settings")} />
          </div>
        </header>
        <main>
          {tab === "sell" && <SellScreen />}
          {tab === "receipts" && <SalesScreen />}
          {tab === "products" && <ProductsScreen />}
          {tab === "shift" && <ShiftScreen />}
          {tab === "settings" && <SettingsScreen sync={sync} onSync={setSync} />}
        </main>
        <div className="toasts">
          {toasts.map((t) => (
            <div key={t.id} className={"toast " + t.kind}>
              {t.text}
            </div>
          ))}
        </div>
      </div>
      <div className="print-only">{printNode}</div>
    </Ctx.Provider>
  );
}

function SyncPill({ sync, onClick }: { sync: SyncStatus | null; onClick: () => void }) {
  if (!sync) return null;
  let cls = "muted";
  let text = "Sync off";
  if (sync.serverUrl) {
    if (sync.pending === 0) {
      cls = "ok";
      text = "Synced";
    } else if (sync.lastError) {
      cls = "warn";
      text = `Offline · ${sync.pending} waiting`;
    } else {
      cls = "muted";
      text = `${sync.pending} to sync`;
    }
  }
  return (
    <button className={"pill " + cls} onClick={onClick} title={sync.lastError ?? "Sync status"}>
      {text}
    </button>
  );
}
