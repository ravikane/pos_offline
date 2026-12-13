import { useEffect, useState } from "react";
import { api, Sale, SaleSummary } from "../api";
import { useApp } from "../App";
import { Modal, Receipt } from "../components";
import { canPrint } from "../platform";
import { dateTime, methodLabel, money, num } from "../money";

export default function SalesScreen() {
  const { shift, settings, fail, notify, print, refreshSync } = useApp();
  const [allShifts, setAllShifts] = useState(!shift);
  const [search, setSearch] = useState("");
  const [list, setList] = useState<SaleSummary[]>([]);
  const [selected, setSelected] = useState<Sale | null>(null);
  const [refunding, setRefunding] = useState(false);

  const load = () =>
    api
      .listSales(allShifts || !shift ? null : shift.id, search)
      .then(setList)
      .catch(fail);

  useEffect(() => {
    load();
  }, [allShifts, search, shift?.id]);

  const open = (id: string) => api.getSale(id).then(setSelected).catch(fail);

  const refundable =
    selected?.kind === "sale" && selected.items.some((i) => i.qty - i.refundedQty > 0) && !!shift;

  return (
    <div className="split">
      <section className="panel">
        <div className="toolbar">
          <input placeholder="Search receipt no." value={search} onChange={(e) => setSearch(e.target.value)} />
          <label className="check">
            <input type="checkbox" checked={allShifts} onChange={(e) => setAllShifts(e.target.checked)} />
            All shifts
          </label>
        </div>
        <table className="table clickable">
          <thead>
            <tr>
              <th>Receipt</th>
              <th>Time</th>
              <th>Items</th>
              <th>Paid by</th>
              <th className="num">Total</th>
            </tr>
          </thead>
          <tbody>
            {list.map((s) => (
              <tr key={s.id} className={selected?.id === s.id ? "selected" : ""} onClick={() => open(s.id)}>
                <td>
                  {s.receiptNo} {s.kind === "refund" && <span className="tag bad">Refund</span>}
                </td>
                <td>{dateTime(s.createdAt)}</td>
                <td>{s.itemCount}</td>
                <td>{methodLabel(s.method)}</td>
                <td className="num">{num(s.total)}</td>
              </tr>
            ))}
          </tbody>
        </table>
        {list.length === 0 && <div className="muted pad">No receipts yet.</div>}
      </section>

      <section className="panel detail">
        {!selected && <div className="muted pad">Select a receipt to view, reprint or refund it.</div>}
        {selected && (
          <>
            <div className="receipt-preview">
              <Receipt sale={selected} settings={settings} />
            </div>
            {selected.refundedTotal > 0 && (
              <div className="note">Already refunded: {money(selected.refundedTotal)}</div>
            )}
            <div className="actions">
              {canPrint && (
                <button onClick={() => print(<Receipt sale={selected} settings={settings} reprint />)}>Reprint</button>
              )}
              {selected.kind === "sale" && (
                <button className="danger" disabled={!refundable} onClick={() => setRefunding(true)}>
                  Refund items
                </button>
              )}
            </div>
            {selected.kind === "sale" && !shift && <div className="muted small">Open a shift to make refunds.</div>}
          </>
        )}
      </section>

      {refunding && selected && (
        <RefundModal
          sale={selected}
          onClose={() => setRefunding(false)}
          onDone={(refund) => {
            setRefunding(false);
            notify(`Refunded ${money(Math.abs(refund.total))} · ${refund.receiptNo}`);
            setSelected(refund);
            load();
            refreshSync();
            print(<Receipt sale={refund} settings={settings} />);
          }}
        />
      )}
    </div>
  );
}

function RefundModal(props: { sale: Sale; onClose: () => void; onDone: (refund: Sale) => void }) {
  const { fail } = useApp();
  const [qty, setQty] = useState<Record<string, number>>({});
  const [reason, setReason] = useState("");
  const [busy, setBusy] = useState(false);
  const items = props.sale.items.filter((i) => i.qty - i.refundedQty > 0);
  const gross = items.reduce((s, i) => s + (qty[i.id] ?? 0) * i.unitPrice, 0);
  const chosen = Object.values(qty).some((q) => q > 0);

  async function submit() {
    setBusy(true);
    try {
      const refund = await api.refundSale(
        props.sale.id,
        Object.entries(qty).map(([saleItemId, q]) => ({ saleItemId, qty: q })),
        reason,
      );
      props.onDone(refund);
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal title={`Refund from ${props.sale.receiptNo}`} onClose={props.onClose} wide>
      <table className="table">
        <thead>
          <tr>
            <th>Item</th>
            <th className="num">Price</th>
            <th className="num">Can refund</th>
            <th className="num">Refund qty</th>
          </tr>
        </thead>
        <tbody>
          {items.map((i) => {
            const left = i.qty - i.refundedQty;
            return (
              <tr key={i.id}>
                <td>{i.name}</td>
                <td className="num">{num(i.unitPrice)}</td>
                <td className="num">{left}</td>
                <td className="num">
                  <input
                    className="qty-input"
                    type="number"
                    min={0}
                    max={left}
                    value={qty[i.id] ?? 0}
                    onChange={(e) => {
                      const n = Math.max(0, Math.min(left, parseInt(e.target.value || "0", 10) || 0));
                      setQty((q) => ({ ...q, [i.id]: n }));
                    }}
                  />
                  <button className="ghost small" onClick={() => setQty((q) => ({ ...q, [i.id]: left }))}>
                    All
                  </button>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      <label className="field">
        Reason
        <input value={reason} placeholder="e.g. damaged, expired, wrong item" onChange={(e) => setReason(e.target.value)} />
      </label>
      <p className="muted small">
        About {money(gross)} back by {methodLabel(props.sale.payments[0]?.method ?? "cash")}
        {props.sale.discount > 0 ? ", less this item's share of the bill discount" : ""}. Items go back into stock.
      </p>
      <div className="actions">
        <button onClick={props.onClose}>Cancel</button>
        <button className="danger" disabled={busy || !chosen || !reason.trim()} onClick={submit}>
          Confirm refund
        </button>
      </div>
    </Modal>
  );
}
