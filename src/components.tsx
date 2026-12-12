// Small shared UI pieces: modal, receipt and shift report printouts.
import { ReactNode, useEffect } from "react";
import type { Sale, Settings, ShiftReport } from "./api";
import { dateTime, methodLabel, num, percent, zero } from "./money";

export function Modal(props: { title: string; onClose: () => void; children: ReactNode; wide?: boolean }) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") props.onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [props.onClose]);

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && props.onClose()}>
      <div className={"modal" + (props.wide ? " wide" : "")} role="dialog" aria-label={props.title}>
        <div className="modal-head">
          <h2>{props.title}</h2>
          <button className="ghost" onClick={props.onClose} aria-label="Close">
            Esc
          </button>
        </div>
        {props.children}
      </div>
    </div>
  );
}

/** An 80mm-style receipt. Used both on screen and for printing. */
export function Receipt({ sale, settings, reprint }: { sale: Sale; settings: Settings; reprint?: boolean }) {
  const isRefund = sale.kind === "refund";
  const taxName = `${settings.taxLabel} ${percent(sale.taxRateBp)}`;
  const showTax = sale.taxRateBp > 0;
  return (
    <div className="receipt">
      <div className="r-center r-strong r-big">{settings.shopName}</div>
      {settings.shopAddress && <div className="r-center">{settings.shopAddress}</div>}
      {settings.taxId && <div className="r-center">Tax ID {settings.taxId}</div>}
      <div className="r-center r-strong r-gap">{isRefund ? "REFUND RECEIPT" : "RECEIPT"}</div>
      {reprint && <div className="r-center">* Copy *</div>}
      <div className="r-row">
        <span>No. {sale.receiptNo}</span>
        <span>{dateTime(sale.createdAt)}</span>
      </div>
      <div className="r-row">
        <span>Cashier: {sale.cashier}</span>
      </div>
      {isRefund && (
        <div className="r-row">
          <span>For receipt {sale.originalReceiptNo}</span>
        </div>
      )}
      <hr />
      {sale.items.map((i) => (
        <div key={i.id} className="r-item">
          <div>{i.name}</div>
          <div className="r-row">
            <span>
              {Math.abs(i.qty)} x {num(i.unitPrice)}
            </span>
            <span>{num(i.lineTotal)}</span>
          </div>
        </div>
      ))}
      <hr />
      <div className="r-row">
        <span>Subtotal</span>
        <span>{num(sale.subtotal)}</span>
      </div>
      {sale.discount !== 0 && (
        <div className="r-row">
          <span>Discount</span>
          <span>-{num(Math.abs(sale.discount))}</span>
        </div>
      )}
      {showTax && !sale.taxInclusive && (
        <div className="r-row">
          <span>{taxName}</span>
          <span>{num(sale.taxAmount)}</span>
        </div>
      )}
      <div className="r-row r-strong r-big">
        <span>
          {isRefund ? "Refunded" : "Total"} ({settings.currencySymbol})
        </span>
        <span>{num(Math.abs(sale.total))}</span>
      </div>
      {sale.payments.map((p, idx) => (
        <div key={idx}>
          <div className="r-row">
            <span>{methodLabel(p.method)}</span>
            <span>{num(p.tendered ?? Math.abs(p.amount))}</span>
          </div>
          {p.change > 0 && (
            <div className="r-row">
              <span>Change</span>
              <span>{num(p.change)}</span>
            </div>
          )}
        </div>
      ))}
      {showTax && sale.taxInclusive && (
        <div className="r-row r-small">
          <span>{taxName} included</span>
          <span>{num(Math.abs(sale.taxAmount))}</span>
        </div>
      )}
      {isRefund && sale.reason && <div className="r-small r-gap">Reason: {sale.reason}</div>}
      <hr />
      <div className="r-center r-small">{settings.receiptFooter}</div>
    </div>
  );
}

export function ShiftReportView({ report, shopName }: { report: ShiftReport; shopName?: string }) {
  const s = report.shift;
  const diff = report.difference;
  return (
    <div className="report">
      {shopName && <div className="r-center r-strong r-big">{shopName}</div>}
      <div className="r-center r-strong">{s.closedAt ? "END OF DAY REPORT" : "SHIFT SO FAR"}</div>
      <div className="r-row">
        <span>Cashier</span>
        <span>{s.cashier}</span>
      </div>
      <div className="r-row">
        <span>Opened</span>
        <span>{dateTime(s.openedAt)}</span>
      </div>
      {s.closedAt && (
        <div className="r-row">
          <span>Closed</span>
          <span>{dateTime(s.closedAt)}</span>
        </div>
      )}
      <hr />
      <div className="r-row">
        <span>Sales ({report.saleCount})</span>
        <span>{num(report.grossSales)}</span>
      </div>
      <div className="r-row">
        <span>Discounts</span>
        <span>-{num(report.discounts)}</span>
      </div>
      <div className="r-row">
        <span>Refunds ({report.refundCount})</span>
        <span>-{num(report.refundsTotal)}</span>
      </div>
      <div className="r-row r-strong">
        <span>Net sales</span>
        <span>{num(report.netSales)}</span>
      </div>
      <div className="r-row r-small">
        <span>Tax</span>
        <span>{num(report.taxAmount)}</span>
      </div>
      <hr />
      {report.byMethod.length === 0 && <div className="r-small">No payments yet</div>}
      {report.byMethod.map((m) => (
        <div className="r-row" key={m.method}>
          <span>{methodLabel(m.method)}</span>
          <span>{num(m.amount)}</span>
        </div>
      ))}
      <hr />
      <div className="r-row">
        <span>Opening cash</span>
        <span>{num(s.openingCash)}</span>
      </div>
      <div className="r-row r-strong">
        <span>Expected in drawer</span>
        <span>{num(report.expectedCash)}</span>
      </div>
      {report.countedCash !== null && (
        <>
          <div className="r-row">
            <span>Counted</span>
            <span>{num(report.countedCash)}</span>
          </div>
          <div className={"r-row r-strong " + (diff === 0 ? "ok" : "bad")}>
            <span>{diff === 0 ? "Drawer balanced" : diff! > 0 ? "Over" : "Short"}</span>
            <span>{num(Math.abs(diff ?? 0))}</span>
          </div>
        </>
      )}
      {s.note && <div className="r-small r-gap">Note: {s.note}</div>}
      {report.topItems.length > 0 && (
        <>
          <hr />
          <div className="r-strong">Top items</div>
          {report.topItems.map((t) => (
            <div className="r-row r-small" key={t.name}>
              <span>
                {t.qty} x {t.name}
              </span>
              <span>{num(t.amount)}</span>
            </div>
          ))}
        </>
      )}
    </div>
  );
}

/** Money text box that keeps the raw text while typing. */
export function MoneyInput(props: {
  value: string;
  onChange: (v: string) => void;
  autoFocus?: boolean;
  placeholder?: string;
  onEnter?: () => void;
  id?: string;
}) {
  return (
    <input
      id={props.id}
      className="money"
      inputMode="decimal"
      value={props.value}
      placeholder={props.placeholder ?? zero()}
      autoFocus={props.autoFocus}
      onChange={(e) => props.onChange(e.target.value)}
      onKeyDown={(e) => e.key === "Enter" && props.onEnter?.()}
    />
  );
}
