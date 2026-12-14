-- Step 2: one shared product list and stock count for all tills.
--
-- Tills never send "there are 48 left". They send what happened ("sold 2",
-- "refunded 1", "delivery +24"), and this function applies each event to the
-- shared stock exactly once. That way two tills selling at the same time can't
-- overwrite each other's numbers.

create table if not exists public.pos_products (
  id         text        primary key,           -- same id as on the tills
  barcode    text,
  name       text        not null,
  price      bigint      not null,              -- whole kyats
  category   text,
  active     boolean     not null default true, -- false = hidden/deleted on a till
  stock      bigint      not null default 0,    -- can go below 0 if two offline tills sold the last one
  updated_at timestamptz not null default now()
);
create index if not exists pos_products_barcode on public.pos_products (barcode);
alter table public.pos_products enable row level security;

create or replace function public.apply_pos_events(p_device text, p_events jsonb)
returns integer
language plpgsql
security definer
set search_path = public
as $$
declare
  e     jsonb;
  item  jsonb;
  p     jsonb;
  added integer;
  total integer := 0;
begin
  for e in select value from jsonb_array_elements(p_events) loop
    insert into pos_events (device_id, event_id, entity, entity_id, payload, created_at)
    values (p_device, (e->>'id')::bigint, e->>'entity', e->>'entityId', e->'payload', (e->>'createdAt')::timestamptz)
    on conflict (device_id, event_id) do nothing;
    get diagnostics added = row_count;
    if added = 0 then
      continue; -- already applied earlier (the till re-sent it)
    end if;
    total := total + 1;

    case e->>'entity'
      when 'product' then
        -- New product: take its starting stock. Existing product: update details only.
        p := e->'payload';
        insert into pos_products (id, barcode, name, price, category, active, stock, updated_at)
        values (p->>'id', nullif(p->>'barcode', ''), p->>'name', (p->>'price')::bigint,
                nullif(p->>'category', ''), coalesce((p->>'active')::boolean, true),
                coalesce((p->>'stock')::bigint, 0), now())
        on conflict (id) do update
          set barcode = excluded.barcode, name = excluded.name, price = excluded.price,
              category = excluded.category, active = excluded.active, updated_at = now();

      when 'product_delete' then
        -- Other tills may still have it on old receipts, so hide rather than erase.
        update pos_products set active = false, updated_at = now() where id = e->>'entityId';

      when 'stock_adjustment' then
        update pos_products
           set stock = stock + (e->'payload'->>'change')::bigint, updated_at = now()
         where id = e->'payload'->'product'->>'id';

      when 'sale', 'refund' then
        -- Sale lines have positive qty (stock goes down), refund lines negative (stock goes up).
        for item in select value from jsonb_array_elements(e->'payload'->'items') loop
          update pos_products
             set stock = stock - (item->>'qty')::bigint, updated_at = now()
           where id = item->>'productId';
        end loop;

      else
        null; -- shift_open / shift_close: stored for reports, no stock effect
    end case;
  end loop;
  return total;
end;
$$;

-- Only the sync function (which uses the secret key) may call this.
revoke execute on function public.apply_pos_events(text, jsonb) from public, anon, authenticated;

-- Handy views for the owner
create or replace view public.stock_levels with (security_invoker = true) as
select name, barcode, category, price as price_ks, stock, active, updated_at at time zone 'Asia/Yangon' as updated_yangon
from public.pos_products
order by active desc, stock asc, name;
