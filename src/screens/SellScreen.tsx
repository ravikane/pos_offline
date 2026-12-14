import { useEffect, useMemo, useRef, useState } from "react";
import { api, PayMethod, Product, Sale } from "../api";
import { useApp } from "../App";
import { Modal, MoneyInput, Receipt } from "../components";
import { isAndroid, isMobile } from "../platform";
import { loadPrinter } from "../printer";
import { currencySymbol, money, num, parseMoney, percent, quickCash, taxFor } from "../money";

interface Line {
  product: Product;
  qty: number;
}

export default function SellScreen() {
  const { shift, settings, notify, fail, printSale, goTo, refreshSync, catalogStamp } = useApp();
  const [products, setProducts] = useState<Product[]>([]);
  const [cart, setCart] = useState<Line[]>([]);
  const [query, setQuery] = useState("");
  const [discountText, setDiscountText] = useState("");
  const [paying, setPaying] = useState(false);
  const [done, setDone] = useState<Sale | null>(null);
  const scanRef = useRef<HTMLInputElement>(null);

  const loadProducts = () => api.listProducts().then(setProducts).catch(fail);
  // Reload when the screen opens and whenever fresh stock arrives from the server.
  useEffect(() => {
    loadProducts();
  }, [catalogStamp]);

  // On phones, focusing the box would pop up the on-screen keyboard after every item.
  const focusScan = () => {
    if (!isMobile) setTimeout(() => scanRef.current?.focus(), 0);
  };

  // The camera runs *behind* the app ("windowed" mode) so we can draw our own
  // frame and Cancel button on top. While scanning, the page turns see-through.
  const [scanning, setScanning] = useState(false);

  async function cancelScan() {
    try {
      const { cancel } = await import("@tauri-apps/plugin-barcode-scanner");
      await cancel(); // makes the pending scan() reject with "cancelled"
    } catch {
      // Nothing to cancel.
    }
  }

  async function scanWithCamera() {
    let backListener: { unregister: () => Promise<void> } | null = null;
    try {
      const { scan, checkPermissions, requestPermissions, Format } = await import("@tauri-apps/plugin-barcode-scanner");
      let perm = await checkPermissions();
      if (perm !== "granted") perm = await requestPermissions();
      if (perm !== "granted") return notify("Allow camera access to scan barcodes", "error");

      // Android's back gesture/button cancels the scan instead of leaving the app.
      try {
        const { onBackButtonPress } = await import("@tauri-apps/api/app");
        backListener = await onBackButtonPress(() => void cancelScan());
      } catch {
        // Older Android shells: the on-screen Cancel button still works.
      }

      document.documentElement.classList.add("scanning");
      setScanning(true);
      const result = await scan({
        windowed: true,
        formats: [Format.EAN13, Format.EAN8, Format.UPC_A, Format.UPC_E, Format.Code128, Format.Code39, Format.QRCode],
      });
      const found = await api.findProduct(result.content);
      if (found) add(found);
      else notify(`No product with barcode "${result.content}"`, "error");
    } catch (e) {
      // Pressing Cancel or Back lands here too; that is not an error worth showing.
      const msg = String(e ?? "");
      if (!/cancel/i.test(msg)) fail(e);
    } finally {
      document.documentElement.classList.remove("scanning");
      setScanning(false);
      if (backListener) await backListener.unregister().catch(() => {});
    }
  }

  const subtotal = cart.reduce((s, l) => s + l.product.price * l.qty, 0);
  const discount = Math.min(parseMoney(discountText) ?? 0, subtotal);
  const net = subtotal - discount;
  const tax = taxFor(net, settings.taxRateBp, settings.taxInclusive);
  const total = settings.taxInclusive ? net : net + tax;
  const itemCount = cart.reduce((s, l) => s + l.qty, 0);

  const matches = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = q
      ? products.filter((p) => p.name.toLowerCase().includes(q) || (p.barcode ?? "").includes(q))
      : products;
    return list.slice(0, 40);
  }, [products, query]);

  function add(product: Product, qty = 1) {
    setCart((c) => {
      const i = c.findIndex((l) => l.product.id === product.id);
      if (i === -1) return [...c, { product, qty }];
      const copy = [...c];
      copy[i] = { ...copy[i], qty: copy[i].qty + qty };
      return copy;
    });
    setQuery("");
    focusScan();
  }

  function setQty(id: string, qty: number) {
    setCart((c) => (qty <= 0 ? c.filter((l) => l.product.id !== id) : c.map((l) => (l.product.id === id ? { ...l, qty } : l))));
  }

  // Enter in the scan box: "8850000000011" adds one, "3*8850000000011" adds three.
  async function onScan() {
    const raw = query.trim();
    if (!raw) return;
    const m = raw.match(/^(\d{1,3})\*(.+)$/);
    const qty = m ? parseInt(m[1], 10) : 1;
    const code = m ? m[2].trim() : raw;
    try {
      const found = await api.findProduct(code);
      if (found) return add(found, qty);
      if (matches.length === 1) return add(matches[0], qty);
      notify(`No product with barcode "${code}"`, "error");
    } catch (e) {
      fail(e);
    }
  }

  // F12 = pay, Delete = remove last line.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (document.querySelector(".modal")) return;
      if (e.key === "F12" && cart.length > 0) {
        e.preventDefault();
        setPaying(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [cart.length]);

  if (!shift) {
    return (
      <div className="empty-state">
        <h2>No shift is open</h2>
        <p>Open a shift and count the starting cash before selling.</p>
        <button className="primary" onClick={() => goTo("shift")}>
          Open a shift
        </button>
      </div>
    );
  }

  async function complete(method: PayMethod, tendered: number | null) {
    try {
      const sale = await api.createSale(
        cart.map((l) => ({ productId: l.product.id, qty: l.qty })),
        discount,
        { method, tendered },
      );
      setPaying(false);
      setDone(sale);
      if (isAndroid && loadPrinter().autoPrint) printSale(sale);
      setCart([]);
      setDiscountText("");
      loadProducts();
      refreshSync();
    } catch (e) {
      fail(e);
    }
  }

  function newSale() {
    setDone(null);
    focusScan();
  }

  return (
    <div className="sell">
      <section className="panel catalog">
        <div className="scan-row">
          <input
            ref={scanRef}
            className="scan"
            autoFocus={!isMobile}
            placeholder={isMobile ? "Search or type a barcode" : "Scan barcode or type a product name, then Enter"}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && onScan()}
          />
          {isMobile && (
            <button className="primary camera" onClick={scanWithCamera}>
              Scan
            </button>
          )}
        </div>
        <div className="grid">
          {matches.map((p) => (
            <button key={p.id} className="product-tile" onClick={() => add(p)}>
              <span className="name">{p.name}</span>
              <span className="price">{money(p.price)}</span>
              <span className={"stock" + (p.stock <= 5 ? " low" : "")}>{p.stock} in stock</span>
            </button>
          ))}
          {matches.length === 0 && <div className="muted pad">No products match "{query}"</div>}
        </div>
      </section>

      <section className="panel cart">
        <div className="cart-head">
          <h2>Current sale</h2>
          {cart.length > 0 && (
            <button className="ghost" onClick={() => setCart([])}>
              Clear
            </button>
          )}
        </div>
        <div className="lines">
          {cart.length === 0 && <div className="muted pad">Scan an item to start a sale.</div>}
          {cart.map((l) => (
            <div key={l.product.id} className="line">
              <div className="line-name">
                <div>{l.product.name}</div>
                <div className="muted small">{money(l.product.price)} each</div>
              </div>
              <div className="qty">
                <button onClick={() => setQty(l.product.id, l.qty - 1)} aria-label="One less">
                  −
                </button>
                <input
                  value={l.qty}
                  inputMode="numeric"
                  onChange={(e) => {
                    const n = parseInt(e.target.value || "0", 10);
                    if (!isNaN(n) && n < 1000) setQty(l.product.id, n);
                  }}
                />
                <button onClick={() => setQty(l.product.id, l.qty + 1)} aria-label="One more">
                  +
                </button>
              </div>
              <div className="line-total">{num(l.product.price * l.qty)}</div>
            </div>
          ))}
        </div>
        <div className="totals">
          <div className="row">
            <span>Items</span>
            <span>{itemCount}</span>
          </div>
          <div className="row">
            <span>Subtotal</span>
            <span>{num(subtotal)}</span>
          </div>
          <div className="row">
            <label htmlFor="discount">Discount ({currencySymbol()})</label>
            <MoneyInput id="discount" value={discountText} onChange={setDiscountText} />
          </div>
          {settings.taxRateBp > 0 && (
            <div className="row muted small">
              <span>
                {settings.taxLabel} {percent(settings.taxRateBp)}
                {settings.taxInclusive ? " (included)" : ""}
              </span>
              <span>{num(tax)}</span>
            </div>
          )}
          <div className="row grand">
            <span>Total</span>
            <span>{money(total)}</span>
          </div>
          <button className="primary pay" disabled={cart.length === 0} onClick={() => setPaying(true)}>
            Pay {money(total)} <kbd>F12</kbd>
          </button>
        </div>
      </section>

      {scanning && (
        <div className="scan-overlay" role="dialog" aria-label="Scanning barcode">
          <div className="scan-hint">Point the camera at the barcode</div>
          <div className="scan-frame" />
          <button className="scan-cancel" onClick={() => void cancelScan()}>
            Cancel
          </button>
        </div>
      )}

      {paying && <PayModal total={total} onClose={() => { setPaying(false); focusScan(); }} onPay={complete} />}

      {done && (
        <Modal title="Sale complete" onClose={newSale}>
          {done.payments[0]?.change > 0 && (
            <div className="change-banner">Give change: {money(done.payments[0].change)}</div>
          )}
          <div className="receipt-preview">
            <Receipt sale={done} settings={settings} />
          </div>
          <div className="actions">
            <button onClick={() => printSale(done)}>Print receipt</button>
            <button className="primary" autoFocus onClick={newSale}>
              New sale (Enter)
            </button>
          </div>
        </Modal>
      )}
    </div>
  );
}

function PayModal(props: { total: number; onClose: () => void; onPay: (m: PayMethod, tendered: number | null) => Promise<void> }) {
  const [method, setMethod] = useState<PayMethod>("cash");
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const tendered = parseMoney(text) ?? props.total;
  const change = tendered - props.total;
  const short = method === "cash" && change < 0;

  const quick = quickCash(props.total);

  async function pay() {
    if (busy || short) return;
    setBusy(true);
    await props.onPay(method, method === "cash" ? tendered : null);
    setBusy(false);
  }

  return (
    <Modal title={`Take payment · ${money(props.total)}`} onClose={props.onClose}>
      <div className="methods">
        {(["cash", "qr", "card"] as PayMethod[]).map((m) => (
          <button key={m} className={method === m ? "selected" : ""} onClick={() => setMethod(m)}>
            {m === "cash" ? "Cash" : m === "qr" ? "Mobile pay" : "Card"}
          </button>
        ))}
      </div>
      {method === "cash" ? (
        <>
          <label className="field">
            Cash received
            <MoneyInput value={text} onChange={setText} autoFocus placeholder={num(props.total)} onEnter={pay} />
          </label>
          <div className="quick">
            {quick.map((q) => (
              <button key={q} onClick={() => setText(num(q))}>
                {q === props.total ? "Exact" : money(q)}
              </button>
            ))}
          </div>
          <div className={"change " + (short ? "bad" : "")}>
            {short ? `Short by ${money(-change)}` : `Change: ${money(change)}`}
          </div>
        </>
      ) : (
        <p className="muted">
          {method === "qr"
            ? "Check the KBZPay, Wave Pay, AYA Pay or other mobile transfer has arrived on the shop's phone, then press Confirm."
            : "Check the card terminal shows the payment as approved, then press Confirm."}
        </p>
      )}
      <div className="actions">
        <button onClick={props.onClose}>Cancel</button>
        <button className="primary" disabled={busy || short} onClick={pay} autoFocus={method !== "cash"}>
          Confirm payment
        </button>
      </div>
    </Modal>
  );
}
