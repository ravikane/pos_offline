-- Step 1 of the Supabase setup: store every event the tills send.
-- (Already done if you followed the first setup guide.)

create table if not exists public.pos_events (
  device_id   text        not null,
  event_id    bigint      not null,
  entity      text        not null,
  entity_id   text        not null,
  payload     jsonb       not null,
  created_at  timestamptz not null,
  received_at timestamptz not null default now(),
  primary key (device_id, event_id)   -- a till sending the same event twice is stored once
);
create index if not exists pos_events_entity_created on public.pos_events (entity, created_at);
alter table public.pos_events enable row level security;

create or replace view public.daily_sales with (security_invoker = true) as
select device_id,
       (created_at at time zone 'Asia/Yangon')::date        as day,
       count(*) filter (where entity = 'sale')               as sales,
       count(*) filter (where entity = 'refund')             as refunds,
       sum((payload->>'total')::bigint)                      as net_total_ks,
       sum((payload->>'taxAmount')::bigint)                  as tax_ks
from public.pos_events
where entity in ('sale', 'refund')
group by device_id, day
order by day desc, device_id;

create or replace view public.receipts with (security_invoker = true) as
select device_id,
       payload->>'receiptNo'                   as receipt_no,
       entity                                  as kind,
       (payload->>'total')::bigint             as total_ks,
       payload->>'cashier'                     as cashier,
       created_at at time zone 'Asia/Yangon'   as time_yangon
from public.pos_events
where entity in ('sale', 'refund')
order by created_at desc;
