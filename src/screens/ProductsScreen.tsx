import { useEffect, useState } from "react";
import { api, Product } from "../api";
import { useApp } from "../App";
import { Modal, MoneyInput } from "../components";
import { currencySymbol, money, num, parseMoney } from "../money";
import { useNarrow } from "../platform";

export default function ProductsScreen() {
  const { fail, catalogStamp } = useApp();
  const [search, setSearch] = useState("");
  const [showInactive, setShowInactive] = useState(false);
  const [list, setList] = useState<Product[]>([]);
  const [editing, setEditing] = useState<Product | "new" | null>(null);
  const [stocking, setStocking] = useState<Product | null>(null);
  const [deleting, setDeleting] = useState<Product | null>(null);
  const narrow = useNarrow();

  const load = () => api.listProducts(search, showInactive).then(setList).catch(fail);
  useEffect(() => {
    load();
  }, [search, showInactive, catalogStamp]);

  return (
    <section className="panel full">
      <div className="toolbar">
        <input placeholder="Search name, barcode or category" value={search} onChange={(e) => setSearch(e.target.value)} />
        <label className="check">
          <input type="checkbox" checked={showInactive} onChange={(e) => setShowInactive(e.target.checked)} />
          Show hidden
        </label>
        <span className="spacer" />
        <button className="primary" onClick={() => setEditing("new")}>
          Add product
        </button>
      </div>
      {narrow ? (
        <div className="product-cards">
          {list.map((p) => (
            <div key={p.id} className={"product-card" + (p.active ? "" : " inactive")}>
              <div className="pc-top">
                <div className="pc-name">
                  {p.name} {!p.active && <span className="tag">Hidden</span>}
                </div>
                <div className="pc-price">{money(p.price)}</div>
              </div>
              <div className="pc-meta">
                <span className="mono">{p.barcode ?? "No barcode"}</span>
                {p.category && <span> · {p.category}</span>}
                <span className={p.stock <= 5 ? " low" : ""}> · {p.stock} in stock</span>
              </div>
              <div className="pc-actions">
                <button onClick={() => setStocking(p)}>Stock</button>
                <button onClick={() => setEditing(p)}>Edit</button>
                <button className="danger-outline" onClick={() => setDeleting(p)}>
                  Delete
                </button>
              </div>
            </div>
          ))}
        </div>
      ) : (
      <table className="table">
        <thead>
          <tr>
            <th>Name</th>
            <th>Barcode</th>
            <th>Category</th>
            <th className="num">Price</th>
            <th className="num">Stock</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {list.map((p) => (
            <tr key={p.id} className={p.active ? "" : "inactive"}>
              <td>
                {p.name} {!p.active && <span className="tag">Hidden</span>}
              </td>
              <td className="mono">{p.barcode ?? "—"}</td>
              <td>{p.category ?? "—"}</td>
              <td className="num">{num(p.price)}</td>
              <td className={"num" + (p.stock <= 5 ? " low" : "")}>{p.stock}</td>
              <td className="num">
                <button className="ghost small" onClick={() => setStocking(p)}>
                  Stock
                </button>
                <button className="ghost small" onClick={() => setEditing(p)}>
                  Edit
                </button>
                <button className="ghost small danger-text" onClick={() => setDeleting(p)}>
                  Delete
                </button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      )}
      {list.length === 0 && <div className="muted pad">No products found.</div>}

      {editing && (
        <ProductForm
          product={editing === "new" ? null : editing}
          onClose={() => setEditing(null)}
          onSaved={() => {
            setEditing(null);
            load();
          }}
        />
      )}
      {deleting && (
        <DeleteConfirm
          product={deleting}
          onClose={() => setDeleting(null)}
          onDone={() => {
            setDeleting(null);
            load();
          }}
        />
      )}
      {stocking && (
        <StockForm
          product={stocking}
          onClose={() => setStocking(null)}
          onSaved={() => {
            setStocking(null);
            load();
          }}
        />
      )}
    </section>
  );
}

function ProductForm(props: { product: Product | null; onClose: () => void; onSaved: () => void }) {
  const { notify, fail } = useApp();
  const p = props.product;
  const [name, setName] = useState(p?.name ?? "");
  const [barcode, setBarcode] = useState(p?.barcode ?? "");
  const [category, setCategory] = useState(p?.category ?? "");
  const [price, setPrice] = useState(p ? num(p.price) : "");
  const [stock, setStock] = useState("0");
  const [active, setActive] = useState(p?.active ?? true);

  async function save() {
    const priceSatang = parseMoney(price);
    if (priceSatang === null) return notify("Enter a valid price", "error");
    try {
      await api.saveProduct({
        id: p?.id ?? null,
        name,
        barcode: barcode || null,
        category: category || null,
        price: priceSatang,
        initialStock: p ? null : parseInt(stock || "0", 10) || 0,
        active,
      });
      notify(p ? "Product updated" : "Product added");
      props.onSaved();
    } catch (e) {
      fail(e);
    }
  }

  return (
    <Modal title={p ? "Edit product" : "Add product"} onClose={props.onClose}>
      <div className="form">
        <label className="field">
          Name
          <input value={name} autoFocus onChange={(e) => setName(e.target.value)} />
        </label>
        <label className="field">
          Barcode (scan it here)
          <input value={barcode} className="mono" onChange={(e) => setBarcode(e.target.value)} />
        </label>
        <label className="field">
          Category
          <input value={category} onChange={(e) => setCategory(e.target.value)} />
        </label>
        <label className="field">
          Price ({currencySymbol()})
          <MoneyInput value={price} onChange={setPrice} />
        </label>
        {!p && (
          <label className="field">
            Starting stock
            <input value={stock} inputMode="numeric" onChange={(e) => setStock(e.target.value)} />
          </label>
        )}
        <label className="check">
          <input type="checkbox" checked={active} onChange={(e) => setActive(e.target.checked)} />
          For sale (untick to hide without deleting)
        </label>
      </div>
      <div className="actions">
        <button onClick={props.onClose}>Cancel</button>
        <button className="primary" onClick={save}>
          Save
        </button>
      </div>
    </Modal>
  );
}

function DeleteConfirm(props: { product: Product; onClose: () => void; onDone: () => void }) {
  const { notify, fail } = useApp();
  async function confirm() {
    try {
      const result = await api.deleteProduct(props.product.id);
      notify(
        result === "deleted"
          ? `${props.product.name} deleted`
          : `${props.product.name} is on old receipts, so it was hidden instead. Tick "Show hidden" to find it again.`,
      );
      props.onDone();
    } catch (e) {
      fail(e);
    }
  }
  return (
    <Modal title="Delete product?" onClose={props.onClose}>
      <p>
        <strong>{props.product.name}</strong> will be removed from the till.
      </p>
      <p className="muted small">
        If it has ever been sold, it is hidden instead of erased, so old receipts and refunds still work. You can bring it
        back with Edit → "For sale".
      </p>
      <div className="actions">
        <button onClick={props.onClose}>Cancel</button>
        <button className="danger" autoFocus onClick={confirm}>
          Delete
        </button>
      </div>
    </Modal>
  );
}

function StockForm(props: { product: Product; onClose: () => void; onSaved: () => void }) {
  const { notify, fail } = useApp();
  const [change, setChange] = useState("");
  const [reason, setReason] = useState("");
  const n = parseInt(change, 10);

  async function save() {
    if (isNaN(n) || n === 0) return notify("Enter a number like 24 or -2", "error");
    try {
      const p = await api.adjustStock(props.product.id, n, reason);
      notify(`${p.name}: stock now ${p.stock}`);
      props.onSaved();
    } catch (e) {
      fail(e);
    }
  }

  return (
    <Modal title={`Stock · ${props.product.name}`} onClose={props.onClose}>
      <p>
        Current stock: <strong>{props.product.stock}</strong>
        {!isNaN(n) && n !== 0 && <> → {props.product.stock + n}</>}
      </p>
      <label className="field">
        Add (+) or remove (−) units
        <input value={change} autoFocus placeholder="e.g. 24 or -2" onChange={(e) => setChange(e.target.value)} onKeyDown={(e) => e.key === "Enter" && save()} />
      </label>
      <label className="field">
        Reason
        <input value={reason} placeholder="Delivery, damaged, stock count…" onChange={(e) => setReason(e.target.value)} />
      </label>
      <div className="actions">
        <button onClick={props.onClose}>Cancel</button>
        <button className="primary" onClick={save}>
          Save
        </button>
      </div>
    </Modal>
  );
}
