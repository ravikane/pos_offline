// Money is kept as integers in the currency's smallest unit everywhere.
// For Myanmar kyat that is whole kyats: 1,500 Ks is stored as 1500.
// configureMoney() is called at start-up with the shop's settings.

let symbol = "Ks";
let decimals = 0;
let fmt = makeFormat();

function makeFormat() {
  return new Intl.NumberFormat("en-US", { minimumFractionDigits: decimals, maximumFractionDigits: decimals });
}

export function configureMoney(s: { currencySymbol: string; currencyDecimals: number }) {
  symbol = s.currencySymbol;
  decimals = s.currencyDecimals;
  fmt = makeFormat();
}

export function currencySymbol(): string {
  return symbol;
}

/** 150000 -> "150,000" (no symbol, for receipts and tables) */
export function num(amount: number): string {
  return fmt.format(amount / 10 ** decimals);
}

/** 150000 -> "150,000 Ks" */
export function money(amount: number): string {
  return (amount < 0 ? "-" : "") + num(Math.abs(amount)) + " " + symbol;
}

/** "1,500" -> 1500. Returns null for empty or invalid input. */
export function parseMoney(input: string): number | null {
  const clean = input.replace(/[,\s]/g, "").replace(symbol, "");
  const pattern = decimals > 0 ? new RegExp(`^\\d*(\\.\\d{0,${decimals}})?$`) : /^\d+$/;
  if (clean === "" || !pattern.test(clean)) return null;
  return Math.round(parseFloat(clean) * 10 ** decimals);
}

/** Placeholder for empty money boxes: "0" for kyat, "0.00" for two-decimal currencies. */
export function zero(): string {
  return num(0);
}

/**
 * Quick-cash buttons: the exact amount, then the next round-up to common notes.
 * Myanmar notes go up to 20,000 Ks, and big bills are often paid in 5,000s and 10,000s.
 */
export function quickCash(total: number): number[] {
  const unit = 10 ** decimals;
  const notes = (decimals === 0 ? [1000, 5000, 10000, 50000] : [20, 100, 500, 1000]).map((n) => n * unit);
  return Array.from(new Set([total, ...notes.map((n) => Math.ceil(total / n) * n)])).slice(0, 5);
}

export function dateTime(iso: string): string {
  const d = new Date(iso);
  return d.toLocaleString("en-GB", { day: "2-digit", month: "short", hour: "2-digit", minute: "2-digit" });
}

export function methodLabel(m: string): string {
  return m === "qr" ? "Mobile pay" : m === "card" ? "Card" : m === "cash" ? "Cash" : m;
}

export function percent(bp: number): string {
  return `${bp / 100}%`;
}

/** Same rounding as tax_for() in db.rs, so the screen total matches the receipt. */
export function taxFor(amount: number, rateBp: number, inclusive: boolean): number {
  if (rateBp <= 0 || amount === 0) return 0;
  const denom = inclusive ? 10000 + rateBp : 10000;
  return Math.sign(amount) * Math.floor((Math.abs(amount) * rateBp + Math.floor(denom / 2)) / denom);
}
