-- Price books (ADR-147 addendum, sc-327): client-specific prices that
-- quotes and the storefront both use.
--
-- - A price book is a named list of product prices, plus an optional
--   discount off the list price of every product it doesn't list.
-- - A client has at most one; its sub-organizations use the nearest one
--   above them when they have none of their own.
-- - Instance-wide, like sales stages and the storefront.

CREATE TABLE sales_price_books (
    id            uuid PRIMARY KEY,
    name          text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    description   text NOT NULL DEFAULT '' CHECK (length(description) <= 2000),
    -- Off the list price of products it doesn't list.
    discount_pct  numeric(5,2) NOT NULL DEFAULT 0 CHECK (discount_pct BETWEEN 0 AND 100),
    active        boolean NOT NULL DEFAULT true,
    version       integer NOT NULL DEFAULT 1,
    created_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX sales_price_books_name ON sales_price_books (lower(btrim(name)));

-- The book's own price for a product, in the product's currency.
CREATE TABLE sales_price_book_prices (
    book_id     uuid NOT NULL REFERENCES sales_price_books (id) ON DELETE CASCADE,
    product_id  uuid NOT NULL REFERENCES catalog_products (id) ON DELETE CASCADE,
    price       numeric(18,4) NOT NULL CHECK (price >= 0),
    PRIMARY KEY (book_id, product_id)
);
CREATE INDEX sales_price_book_prices_product ON sales_price_book_prices (product_id);

-- Which clients use which book (one each).
CREATE TABLE sales_price_book_clients (
    org_id   uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    book_id  uuid NOT NULL REFERENCES sales_price_books (id) ON DELETE CASCADE
);
CREATE INDEX sales_price_book_clients_book ON sales_price_book_clients (book_id);
