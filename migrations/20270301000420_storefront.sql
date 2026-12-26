-- The storefront (ADR-147): what clients may ask to have quoted from the
-- portal. Staff keep categories (with subcategories) and items, each
-- either a catalog product or a generic item with an optional estimated
-- price. A client's request keeps its lines and becomes a sales
-- opportunity for the client.
--
-- - Settings, categories and items are instance-wide, like sales stages.
-- - An item may be limited to some clients (and their sub-organizations).
-- - Requests belong to the client that made them (RLS).

CREATE TABLE storefront_settings (
    id               boolean PRIMARY KEY DEFAULT true CHECK (id),
    -- Whether estimated prices show, unless an item says otherwise.
    show_prices      boolean NOT NULL DEFAULT true,
    -- The currency of generic items' prices and of the opportunities made.
    currency         text NOT NULL DEFAULT 'USD' CHECK (currency ~ '^[A-Z]{3}$'),
    -- Offered to every client, else only to those in storefront_clients.
    all_clients      boolean NOT NULL DEFAULT true,
    -- Client users may request too (approvers and admins always may).
    everyone_requests boolean NOT NULL DEFAULT true,
    -- Clients may describe something that isn't listed.
    allow_custom     boolean NOT NULL DEFAULT true,
    -- Shown at the top of the portal's storefront.
    intro            text NOT NULL DEFAULT '' CHECK (length(intro) <= 4000),
    -- Who owns the opportunity when the client has no account manager.
    default_owner_id uuid REFERENCES users (id) ON DELETE SET NULL,
    -- A team told about every request.
    notify_team_id   uuid REFERENCES teams (id) ON DELETE SET NULL,
    version          integer NOT NULL DEFAULT 1,
    updated_at       timestamptz NOT NULL DEFAULT now()
);
INSERT INTO storefront_settings (id) VALUES (true);

-- The clients it's offered to when not all are (and their sub-organizations).
CREATE TABLE storefront_clients (
    org_id  uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE
);

-- Categories, and subcategories under them (two levels).
CREATE TABLE storefront_categories (
    id           uuid PRIMARY KEY,
    parent_id    uuid REFERENCES storefront_categories (id) ON DELETE RESTRICT,
    name         text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    description  text NOT NULL DEFAULT '' CHECK (length(description) <= 2000),
    position     integer NOT NULL DEFAULT 0,
    created_at   timestamptz NOT NULL DEFAULT now(),
    CHECK (parent_id IS DISTINCT FROM id)
);
CREATE UNIQUE INDEX storefront_categories_name
    ON storefront_categories (coalesce(parent_id, '00000000-0000-0000-0000-000000000000'::uuid), lower(btrim(name)));

CREATE TABLE storefront_items (
    id           uuid PRIMARY KEY,
    category_id  uuid REFERENCES storefront_categories (id) ON DELETE RESTRICT,
    -- A catalog product, whose name, description, unit, billing and price
    -- fill what the item leaves out. None: a generic item (which has a
    -- name), or a product that was deleted since.
    product_id   uuid REFERENCES catalog_products (id) ON DELETE SET NULL,
    name         text CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    description  text NOT NULL DEFAULT '' CHECK (length(description) <= 4000),
    -- The estimated price (the low end of a range with price_max), in the
    -- item's currency. For a product, none means the product's price.
    price        numeric(18,4) CHECK (price >= 0),
    price_max    numeric(18,4) CHECK (price_max >= 0),
    currency     text CHECK (currency ~ '^[A-Z]{3}$'),
    billing      text CHECK (billing IN ('one_time', 'monthly', 'quarterly', 'annual')),
    unit         text CHECK (length(unit) BETWEEN 1 AND 32),
    -- inherit follows the storefront's setting.
    show_price   text NOT NULL DEFAULT 'inherit' CHECK (show_price IN ('inherit', 'show', 'hide')),
    image_key    text,
    image_type   text CHECK (image_type IN ('image/png', 'image/jpeg', 'image/webp', 'image/gif')),
    active       boolean NOT NULL DEFAULT true,
    position     integer NOT NULL DEFAULT 0,
    version      integer NOT NULL DEFAULT 1,
    created_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    CHECK (price_max IS NULL OR (price IS NOT NULL AND price_max >= price))
);
CREATE INDEX storefront_items_category ON storefront_items (category_id, position);
CREATE INDEX storefront_items_product ON storefront_items (product_id);

-- An item listed here shows only to these clients and their sub-organizations.
CREATE TABLE storefront_item_orgs (
    item_id  uuid NOT NULL REFERENCES storefront_items (id) ON DELETE CASCADE,
    org_id   uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    PRIMARY KEY (item_id, org_id)
);
CREATE INDEX storefront_item_orgs_org ON storefront_item_orgs (org_id);

-- What a client asked for.
CREATE TABLE storefront_requests (
    id              uuid PRIMARY KEY,
    -- The client.
    org_id          uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    number          bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    contact_id      uuid REFERENCES crm_contacts (id) ON DELETE SET NULL,
    -- The requester's name as it was, should the contact go.
    requester_name  text NOT NULL CHECK (length(requester_name) <= 200),
    opportunity_id  uuid REFERENCES sales_opportunities (id) ON DELETE SET NULL,
    -- Something that isn't listed, in the client's words.
    custom_request  text NOT NULL DEFAULT '' CHECK (length(custom_request) <= 4000),
    note            text NOT NULL DEFAULT '' CHECK (length(note) <= 4000),
    currency        text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX storefront_requests_org ON storefront_requests (org_id, created_at DESC);
CREATE INDEX storefront_requests_opportunity ON storefront_requests (opportunity_id);

-- Its lines, as the items were when asked for.
CREATE TABLE storefront_request_lines (
    id            uuid PRIMARY KEY,
    request_id    uuid NOT NULL REFERENCES storefront_requests (id) ON DELETE CASCADE,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    position      integer NOT NULL,
    item_id       uuid REFERENCES storefront_items (id) ON DELETE SET NULL,
    product_id    uuid REFERENCES catalog_products (id) ON DELETE SET NULL,
    name          text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 300),
    quantity      numeric(18,4) NOT NULL CHECK (quantity > 0),
    unit          text NOT NULL DEFAULT 'each' CHECK (length(unit) BETWEEN 1 AND 32),
    billing       text NOT NULL DEFAULT 'one_time'
                  CHECK (billing IN ('one_time', 'monthly', 'quarterly', 'annual')),
    note          text NOT NULL DEFAULT '' CHECK (length(note) <= 1000),
    -- The estimate per unit as it stood, and whether the client saw it.
    price         numeric(18,4) CHECK (price >= 0),
    price_max     numeric(18,4) CHECK (price_max >= 0),
    currency      text CHECK (currency ~ '^[A-Z]{3}$'),
    price_shown   boolean NOT NULL DEFAULT false
);
CREATE INDEX storefront_request_lines_request ON storefront_request_lines (request_id, position);

ALTER TABLE storefront_requests ENABLE ROW LEVEL SECURITY;
ALTER TABLE storefront_request_lines ENABLE ROW LEVEL SECURITY;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['storefront_requests', 'storefront_request_lines'] LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;
