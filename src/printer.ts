// Bluetooth receipt printing on Android.
// The printer choice is stored on this device only (each phone pairs its own printer).
import { invoke } from "@tauri-apps/api/core";
import type { Sale, Settings, ShiftReport } from "./api";
import { canvasToEscPos, PaperDots, PrintLine, renderLines, toBase64 } from "./escpos";
import { dateTime, methodLabel, num, percent } from "./money";

export interface BtPrinter {
  name: string;
  address: string;
}

export interface PrinterConfig {
  address: string;
  name: string;
  /** 384 = 58 mm paper, 576 = 80 mm paper */
  dots: PaperDots;
  autoPrint: boolean;
  openDrawer: boolean;
}

const KEY = "pos.printer";
const DEFAULT: PrinterConfig = { address: "", name: "", dots: 384, autoPrint: false, openDrawer: false };

export function loadPrinter(): PrinterConfig {
  try {
    const raw = localStorage.getItem(KEY);
    return raw ? { ...DEFAULT, ...JSON.parse(raw) } : DEFAULT;
  } catch {
    return DEFAULT;
  }
}

export function savePrinter(cfg: PrinterConfig) {
  try {
    localStorage.setItem(KEY, JSON.stringify(cfg));
  } catch {
    // Storage unavailable: the choice just won't be remembered.
  }
}

export async function listPrinters(): Promise<BtPrinter[]> {
  const res = await invoke<{ printers: BtPrinter[] }>("plugin:bt-printer|list_printers");
  return res.printers;
}

async function send(lines: PrintLine[], openDrawer = false) {
  const cfg = loadPrinter();
  if (!cfg.address) throw "Choose a receipt printer in Settings → Printer first.";
  const bytes = canvasToEscPos(renderLines(lines, cfg.dots), { openDrawer: openDrawer && cfg.openDrawer });
  await invoke("plugin:bt-printer|print", { address: cfg.address, data: toBase64(bytes) });
}

// ---- What goes on the paper (mirrors the on-screen receipt) ----------------

export function receiptLines(sale: Sale, s: Settings, reprint = false): PrintLine[] {
  const isRefund = sale.kind === "refund";
  const taxName = `${s.taxLabel} ${percent(sale.taxRateBp)}`;
  const lines: PrintLine[] = [{ center: s.shopName, big: true }];
  if (s.shopAddress) lines.push({ center: s.shopAddress, small: true });
  if (s.taxId) lines.push({ center: `Tax ID ${s.taxId}`, small: true });
  lines.push({ center: isRefund ? "REFUND RECEIPT" : "RECEIPT", bold: true, gap: 6 });
  if (reprint) lines.push({ center: "* Copy *", small: true });
  lines.push({ left: `No. ${sale.receiptNo}`, right: dateTime(sale.createdAt) });
  lines.push({ left: `Cashier: ${sale.cashier}` });
  if (isRefund && sale.originalReceiptNo) lines.push({ left: `For receipt ${sale.originalReceiptNo}` });
  lines.push({ rule: true });
  for (const i of sale.items) {
    lines.push({ left: i.name });
    lines.push({ left: `  ${Math.abs(i.qty)} x ${num(i.unitPrice)}`, right: num(i.lineTotal) });
  }
  lines.push({ rule: true });
  lines.push({ left: "Subtotal", right: num(sale.subtotal) });
  if (sale.discount !== 0) lines.push({ left: "Discount", right: `-${num(Math.abs(sale.discount))}` });
  if (sale.taxRateBp > 0 && !sale.taxInclusive) lines.push({ left: taxName, right: num(sale.taxAmount) });
  lines.push({
    left: `${isRefund ? "Refunded" : "Total"} (${s.currencySymbol})`,
    right: num(Math.abs(sale.total)),
    big: true,
  });
  for (const p of sale.payments) {
    lines.push({ left: methodLabel(p.method), right: num(p.tendered ?? Math.abs(p.amount)) });
    if (p.change > 0) lines.push({ left: "Change", right: num(p.change) });
  }
  if (sale.taxRateBp > 0 && sale.taxInclusive) {
    lines.push({ left: `${taxName} included`, right: num(Math.abs(sale.taxAmount)), small: true });
  }
  if (isRefund && sale.reason) lines.push({ left: `Reason: ${sale.reason}`, small: true });
  lines.push({ rule: true });
  if (s.receiptFooter) lines.push({ center: s.receiptFooter });
  return lines;
}

export function reportLines(r: ShiftReport, shopName: string): PrintLine[] {
  const sh = r.shift;
  const lines: PrintLine[] = [
    { center: shopName, big: true },
    { center: sh.closedAt ? "END OF DAY REPORT" : "SHIFT SO FAR", bold: true },
    { left: "Cashier", right: sh.cashier },
    { left: "Opened", right: dateTime(sh.openedAt) },
  ];
  if (sh.closedAt) lines.push({ left: "Closed", right: dateTime(sh.closedAt) });
  lines.push(
    { rule: true },
    { left: `Sales (${r.saleCount})`, right: num(r.grossSales) },
    { left: "Discounts", right: `-${num(r.discounts)}` },
    { left: `Refunds (${r.refundCount})`, right: `-${num(r.refundsTotal)}` },
    { left: "Net sales", right: num(r.netSales), bold: true },
    { left: "Tax", right: num(r.taxAmount), small: true },
    { rule: true },
  );
  for (const m of r.byMethod) lines.push({ left: methodLabel(m.method), right: num(m.amount) });
  lines.push(
    { rule: true },
    { left: "Opening cash", right: num(sh.openingCash) },
    { left: "Expected in drawer", right: num(r.expectedCash), bold: true },
  );
  if (r.countedCash !== null) {
    const d = r.difference ?? 0;
    lines.push(
      { left: "Counted", right: num(r.countedCash) },
      { left: d === 0 ? "Drawer balanced" : d > 0 ? "Over" : "Short", right: num(Math.abs(d)), bold: true },
    );
  }
  if (sh.note) lines.push({ left: `Note: ${sh.note}`, small: true });
  if (r.topItems.length) {
    lines.push({ rule: true }, { left: "Top items", bold: true });
    for (const t of r.topItems) lines.push({ left: `${t.qty} x ${t.name}`, right: num(t.amount), small: true });
  }
  return lines;
}

export function printSaleBt(sale: Sale, settings: Settings, reprint = false) {
  const paidCash = sale.kind === "sale" && sale.payments.some((p) => p.method === "cash");
  return send(receiptLines(sale, settings, reprint), paidCash && !reprint);
}

export function printReportBt(report: ShiftReport, shopName: string) {
  return send(reportLines(report, shopName));
}

export function printTestBt(settings: Settings) {
  return send([
    { center: settings.shopName, big: true },
    { center: "Printer test", bold: true },
    { rule: true },
    { left: "Bread loaf", right: num(2500) },
    { left: "ဝယ်ယူအားပေးမှုအတွက် ကျေးဇူးတင်ပါသည်။" },
    { rule: true },
    { center: "If you can read this, printing works." },
  ]);
}
