// Typed wrappers around the Rust commands in src-tauri/src/lib.rs.
// All money values are integers in the currency's smallest unit (whole kyats for MMK).
import { invoke } from "@tauri-apps/api/core";

export type PayMethod = "cash" | "qr" | "card";

export interface Settings {
  deviceId: string;
  shopName: string;
  shopAddress: string;
  taxId: string;
  receiptPrefix: string;
  receiptFooter: string;
  currencySymbol: string;
  currencyDecimals: number;
  taxLabel: string;
  taxRateBp: number;
  taxInclusive: boolean;
  serverUrl: string;
}
export type SettingsInput = Omit<Settings, "deviceId" | "currencyDecimals">;

export interface Product {
  id: string;
  barcode: string | null;
  name: string;
  price: number;
  stock: number;
  category: string | null;
  active: boolean;
}

export interface ProductInput {
  id: string | null;
  barcode: string | null;
  name: string;
  price: number;
  initialStock: number | null;
  category: string | null;
  active: boolean;
}

export interface Shift {
  id: string;
  cashier: string;
  openedAt: string;
  openingCash: number;
  closedAt: string | null;
  countedCash: number | null;
  expectedCash: number | null;
  note: string | null;
}

export interface SaleItem {
  id: string;
  productId: string;
  name: string;
  barcode: string | null;
  qty: number;
  unitPrice: number;
  lineTotal: number;
  refundOfItemId: string | null;
  refundedQty: number;
}

export interface Payment {
  method: PayMethod;
  amount: number;
  tendered: number | null;
  change: number;
}

export interface Sale {
  id: string;
  receiptNo: string;
  kind: "sale" | "refund";
  originalSaleId: string | null;
  originalReceiptNo: string | null;
  shiftId: string;
  cashier: string;
  subtotal: number;
  discount: number;
  total: number;
  taxAmount: number;
  taxRateBp: number;
  taxInclusive: boolean;
  reason: string | null;
  createdAt: string;
  items: SaleItem[];
  payments: Payment[];
  refundedTotal: number;
}

export interface SaleSummary {
  id: string;
  receiptNo: string;
  kind: "sale" | "refund";
  total: number;
  itemCount: number;
  method: PayMethod | "";
  createdAt: string;
}

export interface ShiftReport {
  shift: Shift;
  saleCount: number;
  refundCount: number;
  grossSales: number;
  discounts: number;
  refundsTotal: number;
  netSales: number;
  taxAmount: number;
  byMethod: { method: PayMethod; amount: number }[];
  expectedCash: number;
  countedCash: number | null;
  difference: number | null;
  topItems: { name: string; qty: number; amount: number }[];
}

export interface SyncStatus {
  serverUrl: string;
  pending: number;
  sent: number;
  lastAttemptAt: string | null;
  lastSuccessAt: string | null;
  lastError: string | null;
  /** When the shared product list and stock were last downloaded. */
  lastPullAt: string | null;
  catalogShared: boolean;
}

export const api = {
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (input: SettingsInput) => invoke<Settings>("save_settings", { input }),

  listProducts: (search = "", includeInactive = false) =>
    invoke<Product[]>("list_products", { search, includeInactive }),
  findProduct: (barcode: string) => invoke<Product | null>("find_product", { barcode }),
  saveProduct: (input: ProductInput) => invoke<Product>("save_product", { input }),
  adjustStock: (productId: string, change: number, reason: string) =>
    invoke<Product>("adjust_stock", { productId, change, reason }),
  /** Resolves to "deleted" (never sold) or "hidden" (on old receipts, so kept for history). */
  deleteProduct: (productId: string) => invoke<"deleted" | "hidden">("delete_product", { productId }),
  lowStock: (threshold = 5) => invoke<Record<string, number>>("low_stock", { threshold }),

  currentShift: () => invoke<Shift | null>("current_shift"),
  openShift: (cashier: string, openingCash: number) => invoke<Shift>("open_shift", { cashier, openingCash }),
  closeShift: (countedCash: number, note: string) => invoke<ShiftReport>("close_shift", { countedCash, note }),
  shiftReport: (shiftId: string) => invoke<ShiftReport>("shift_report", { shiftId }),
  listShifts: (limit = 30) => invoke<Shift[]>("list_shifts", { limit }),

  createSale: (lines: { productId: string; qty: number }[], discount: number, payment: { method: PayMethod; tendered: number | null }) =>
    invoke<Sale>("create_sale", { lines, discount, payment }),
  refundSale: (saleId: string, lines: { saleItemId: string; qty: number }[], reason: string) =>
    invoke<Sale>("refund_sale", { saleId, lines, reason }),
  getSale: (id: string) => invoke<Sale>("get_sale", { id }),
  listSales: (shiftId: string | null, search = "", limit = 200) =>
    invoke<SaleSummary[]>("list_sales", { shiftId, search, limit }),

  syncStatus: () => invoke<SyncStatus>("sync_status"),
  syncNow: () => invoke<SyncStatus>("sync_now"),
  backupNow: () => invoke<string>("backup_now"),
};

/** Tauri rejects with the Rust error string; make sure we always show text. */
export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return "Something went wrong";
}
