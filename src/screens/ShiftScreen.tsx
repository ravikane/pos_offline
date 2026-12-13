import { useEffect, useState } from "react";
import { api, Shift, ShiftReport } from "../api";
import { useApp } from "../App";
import { Modal, MoneyInput, ShiftReportView } from "../components";
import { canPrint } from "../platform";
import { currencySymbol, dateTime, money, parseMoney } from "../money";

export default function ShiftScreen() {
  const { shift, settings, refreshShift, notify, fail, print, goTo, refreshSync } = useApp();
  const [live, setLive] = useState<ShiftReport | null>(null);
  const [history, setHistory] = useState<Shift[]>([]);
  const [viewing, setViewing] = useState<ShiftReport | null>(null);

  // Open form
  const [cashier, setCashier] = useState("");
  const [opening, setOpening] = useState("");
  // Close form
  const [counted, setCounted] = useState("");
  const [note, setNote] = useState("");

  const load = () => {
    api.listShifts(30).then(setHistory).catch(fail);
    if (shift) api.shiftReport(shift.id).then(setLive).catch(fail);
    else setLive(null);
  };
  useEffect(load, [shift?.id]);

  async function openShift() {
    const cash = parseMoney(opening || "0");
    if (cash === null) return notify("Enter the starting cash, e.g. 100000", "error");
    try {
      await api.openShift(cashier, cash);
      await refreshShift();
      refreshSync();
      notify("Shift opened");
      goTo("sell");
    } catch (e) {
      fail(e);
    }
  }

  async function closeShift() {
    const cash = parseMoney(counted);
    if (cash === null) return notify("Count the drawer and enter the total", "error");
    try {
      const report = await api.closeShift(cash, note);
      await refreshShift();
      refreshSync();
      setCounted("");
      setNote("");
      setViewing(report);
      notify("Shift closed and backed up");
    } catch (e) {
      fail(e);
    }
  }

  const countedSatang = parseMoney(counted);
  const diff = live && countedSatang !== null ? countedSatang - live.expectedCash : null;

  return (
    <div className="split">
      <section className="panel">
        {!shift ? (
          <div className="form narrow">
            <h2>Open a shift</h2>
            <p className="muted">Count the cash in the drawer before the first sale.</p>
            <label className="field">
              Cashier name
              <input value={cashier} autoFocus onChange={(e) => setCashier(e.target.value)} />
            </label>
            <label className="field">
              Starting cash in drawer ({currencySymbol()})
              <MoneyInput value={opening} onChange={setOpening} onEnter={openShift} />
            </label>
            <button className="primary" onClick={openShift}>
              Open shift
            </button>
          </div>
        ) : (
          <>
            <div className="cart-head">
              <h2>Current shift</h2>
              <span className="muted">since {dateTime(shift.openedAt)}</span>
            </div>
            {live && <ShiftReportView report={live} />}
            <div className="form close-form">
              <h3>Close shift (end of day)</h3>
              <label className="field">
                Cash counted in drawer ({currencySymbol()})
                <MoneyInput value={counted} onChange={setCounted} />
              </label>
              {diff !== null && (
                <div className={"change " + (diff === 0 ? "" : "bad")}>
                  {diff === 0 ? "Drawer balances" : `${diff > 0 ? "Over" : "Short"} by ${money(Math.abs(diff))}`}
                </div>
              )}
              <label className="field">
                Note (optional)
                <input value={note} onChange={(e) => setNote(e.target.value)} />
              </label>
              <button className="primary" disabled={countedSatang === null} onClick={closeShift}>
                Close shift
              </button>
            </div>
          </>
        )}
      </section>

      <section className="panel">
        <h2>Past shifts</h2>
        <table className="table clickable">
          <thead>
            <tr>
              <th>Opened</th>
              <th>Cashier</th>
              <th>Status</th>
            </tr>
          </thead>
          <tbody>
            {history.map((s) => (
              <tr key={s.id} onClick={() => api.shiftReport(s.id).then(setViewing).catch(fail)}>
                <td>{dateTime(s.openedAt)}</td>
                <td>{s.cashier}</td>
                <td>
                  {s.closedAt ? (
                    s.countedCash === s.expectedCash ? (
                      <span className="tag ok">Balanced</span>
                    ) : (
                      <span className="tag bad">
                        {money((s.countedCash ?? 0) - (s.expectedCash ?? 0))}
                      </span>
                    )
                  ) : (
                    <span className="tag">Open</span>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        {history.length === 0 && <div className="muted pad">No shifts yet.</div>}
      </section>

      {viewing && (
        <Modal title="Shift report" onClose={() => setViewing(null)}>
          <div className="receipt-preview">
            <ShiftReportView report={viewing} shopName={settings.shopName} />
          </div>
          <div className="actions">
            {canPrint && (
              <button onClick={() => print(<ShiftReportView report={viewing} shopName={settings.shopName} />)}>Print</button>
            )}
            <button className="primary" autoFocus onClick={() => setViewing(null)}>
              Done
            </button>
          </div>
        </Modal>
      )}
    </div>
  );
}
