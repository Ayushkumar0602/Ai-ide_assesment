use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
    time::Duration,
};

use control_plane_application::ApplicationError;
use tokio::process::Command;
use uuid::Uuid;
use zip::{ZipWriter, write::SimpleFileOptions};

/// Hidden grading suite packaged separately from candidate workspace trust domain.
pub struct PackagedTemplate {
    pub workspace_zip: Vec<u8>,
    pub hidden_tests: Vec<(String, String)>,
}

/// Validates and shallow-clones a public HTTPS GitHub repository into a clean ZIP archive,
/// separating any `hidden-tests/` or `*hidden*.test.*` files into an isolated grading bundle.
pub async fn clone_github_repo_to_package(
    github_url: &str,
) -> Result<PackagedTemplate, ApplicationError> {
    let trimmed = github_url.trim().trim_end_matches('/');
    let rest = trimmed.strip_prefix("https://github.com/").ok_or_else(|| {
        ApplicationError::Infrastructure(
            "github_url must be a valid public https://github.com/<owner>/<repo> URL".to_string(),
        )
    })?;
    let mut parts = rest.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(ApplicationError::Infrastructure(
            "github_url must be a valid public https://github.com/<owner>/<repo> URL".to_string(),
        ));
    };
    let valid_seg = |s: &str| {
        !s.is_empty()
            && !s.starts_with('-')
            && !s.starts_with('.')
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    };
    if !valid_seg(owner) || !valid_seg(repo) {
        return Err(ApplicationError::Infrastructure(
            "invalid owner or repo name in github_url".to_string(),
        ));
    }

    let tmp_dir = std::env::temp_dir().join(format!("gh-import-{}", Uuid::new_v4()));
    let mut cmd = Command::new("git");
    cmd.args(["clone", "--depth", "1", "--single-branch", "--", trimmed])
        .arg(&tmp_dir)
        .env_clear()
        .env("PATH", "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin")
        .env("GIT_TERMINAL_PROMPT", "0")
        .kill_on_drop(true);

    let out = tokio::time::timeout(Duration::from_secs(25), cmd.output())
        .await
        .map_err(|_| ApplicationError::Infrastructure("git clone timed out after 25s".to_string()))?
        .map_err(|e| ApplicationError::Infrastructure(format!("failed running git clone: {e}")))?;

    if !out.status.success() {
        let _ = fs::remove_dir_all(&tmp_dir);
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(ApplicationError::Infrastructure(format!(
            "git clone failed: {}",
            stderr.trim()
        )));
    }

    tokio::task::spawn_blocking(move || {
        let mut cursor = Cursor::new(Vec::with_capacity(64 * 1024));
        let mut hidden_tests = Vec::new();
        let mut file_count = 0usize;
        let mut total_bytes = 0usize;
        let pack_res = {
            let mut zw = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            let res = collect_cloned_files(
                &tmp_dir,
                &tmp_dir,
                &mut zw,
                opts,
                &mut hidden_tests,
                &mut file_count,
                &mut total_bytes,
            );
            let _ = zw.finish();
            res
        };
        let _ = fs::remove_dir_all(&tmp_dir);
        pack_res
            .map_err(|e| ApplicationError::Infrastructure(format!("packing repo failed: {e}")))?;

        Ok(PackagedTemplate {
            workspace_zip: cursor.into_inner(),
            hidden_tests,
        })
    })
    .await
    .map_err(|e| ApplicationError::Infrastructure(format!("repo pack task panicked: {e}")))?
}

fn collect_cloned_files(
    base: &Path,
    dir: &Path,
    zw: &mut ZipWriter<&mut Cursor<Vec<u8>>>,
    opts: SimpleFileOptions,
    hidden_tests: &mut Vec<(String, String)>,
    file_count: &mut usize,
    total_bytes: &mut usize,
) -> std::io::Result<()> {
    const MAX_FILES: usize = 5_000;
    const MAX_TOTAL_BYTES: usize = 128 * 1024 * 1024;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == ".git" || name == "node_modules" || entry.file_type()?.is_symlink() {
            continue;
        }
        if path.is_dir() {
            collect_cloned_files(base, &path, zw, opts, hidden_tests, file_count, total_bytes)?;
            continue;
        }
        let Ok(rel_path) = path.strip_prefix(base) else {
            continue;
        };
        let rel = rel_path.to_string_lossy().replace('\\', "/");
        let bytes = fs::read(&path)?;
        if bytes.len() > 2 * 1024 * 1024 {
            continue;
        }
        *file_count += 1;
        *total_bytes += bytes.len();
        if *file_count > MAX_FILES || *total_bytes > MAX_TOTAL_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "imported repository exceeds archive limits",
            ));
        }
        if rel.starts_with("hidden-tests/")
            || rel.contains(".hidden.")
            || rel.contains("hidden.grade.")
        {
            if let Ok(text) = String::from_utf8(bytes) {
                let file_name = rel
                    .rsplit('/')
                    .next()
                    .unwrap_or("hidden.test.js")
                    .to_string();
                hidden_tests.push((file_name, text));
            }
            continue;
        }
        if zw.start_file(&rel, opts).is_ok() {
            let _ = zw.write_all(&bytes);
        }
    }
    Ok(())
}

/// Builds the requested built-in repository template + its separated hidden grading suite.
pub fn build_template_package(template_id: &str) -> PackagedTemplate {
    if template_id == "node-todo-debug" {
        return build_todo_sample();
    }
    build_shopsphere_fullstack_sqlite()
}

fn pack_files(files: &[(&str, &str)]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default();
        for (path, content) in files {
            if zw.start_file(*path, opts).is_ok() {
                let _ = zw.write_all(content.as_bytes());
            }
        }
        let _ = zw.finish();
    }
    cursor.into_inner()
}

fn build_todo_sample() -> PackagedTemplate {
    let files: &[(&str, &str)] = &[
        (
            "README.md",
            "# Bugfix: Todo API Backend\n\n\
             There exist bugs in the application. Your task is to fix them.\n\n\
             ## Bug Description\n\
             The Todo API health endpoint currently responds with an unhealthy `503` payload, \
             and `POST /todos` persists empty or whitespace-only titles without input validation.\n\n\
             ## Steps to Reproduce\n\
             1. Open `server.js` and inspect `GET /health` and `POST /todos`.\n\
             2. Click **Run Tests** or open **Terminal** on demand and run `npm test`.\n\n\
             ## Expected Behavior\n\
             - `GET /health` responds with HTTP `200` and `{ \"status\": \"ok\" }`.\n\
             - `POST /todos` rejects blank/missing `title` with HTTP `400`.\n",
        ),
        (
            "package.json",
            "{\n  \"name\": \"todo-api-assessment\",\n  \"version\": \"1.0.0\",\n  \"scripts\": {\n    \"start\": \"node server.js\",\n    \"test\": \"node --test test/public.test.js\"\n  }\n}\n",
        ),
        (
            "package-lock.json",
            "{\n  \"name\": \"todo-api-assessment\",\n  \"version\": \"1.0.0\",\n  \"lockfileVersion\": 3\n}\n",
        ),
        (
            "server.js",
            r#"const http = require('node:http');

function createServer() {
  const todos = [{ id: 1, title: 'Inspect failing tests', done: false }];
  return http.createServer(async (req, res) => {
    const url = new URL(req.url, 'http://localhost');
    if (req.method === 'GET' && url.pathname === '/') {
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      res.end('<html><body><h2>Todo API Live Preview</h2></body></html>');
      return;
    }
    // BUG 1: Returns 503 broken instead of 200 ok
    if (req.method === 'GET' && url.pathname === '/health') {
      res.writeHead(503, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ status: 'broken' }));
      return;
    }
    if (req.method === 'GET' && url.pathname === '/todos') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ todos }));
      return;
    }
    if (req.method === 'POST' && url.pathname === '/todos') {
      let body = '';
      for await (const chunk of req) body += chunk;
      const parsed = JSON.parse(body || '{}');
      // BUG 2: Missing validation for blank/missing title (should return 400)
      const item = { id: todos.length + 1, title: parsed.title, done: false };
      todos.push(item);
      res.writeHead(201, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify(item));
      return;
    }
    res.writeHead(404, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ error: 'Not found' }));
  });
}

if (require.main === module) {
  const port = Number(process.env.PORT || 3000);
  const host = process.env.HOST || '0.0.0.0';
  createServer().listen(port, host, () => console.log(`Listening on ${host}:${port}`));
}
module.exports = { createServer };
"#,
        ),
        (
            "test/public.test.js",
            r#"const test = require('node:test');
const assert = require('node:assert/strict');
const { createServer } = require('../server.js');

test('GET /health returns 200 ok', async () => {
  const srv = createServer();
  await new Promise((r) => srv.listen(0, '127.0.0.1', r));
  try {
    const res = await fetch(`http://127.0.0.1:${srv.address().port}/health`);
    assert.equal(res.status, 200);
    assert.equal((await res.json()).status, 'ok');
  } finally { srv.close(); }
});

test('POST /todos rejects empty title with 400', async () => {
  const srv = createServer();
  await new Promise((r) => srv.listen(0, '127.0.0.1', r));
  try {
    const res = await fetch(`http://127.0.0.1:${srv.address().port}/todos`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ title: '' }),
    });
    assert.equal(res.status, 400);
  } finally { srv.close(); }
});
"#,
        ),
    ];

    let hidden_test = r#"
const test = require('node:test');
const assert = require('node:assert/strict');
const { createServer } = require('./server.js');

test('hidden: GET /health returns 200 ok', async () => {
  const srv = createServer();
  await new Promise((r) => srv.listen(0, '127.0.0.1', r));
  try {
    const res = await fetch(`http://127.0.0.1:${srv.address().port}/health`);
    assert.equal(res.status, 200);
    assert.equal((await res.json()).status, 'ok');
  } finally { srv.close(); }
});

test('hidden: POST /todos rejects blank title with 400 and persists valid todo', async () => {
  const srv = createServer();
  await new Promise((r) => srv.listen(0, '127.0.0.1', r));
  const port = srv.address().port;
  try {
    const bad = await fetch(`http://127.0.0.1:${port}/todos`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ title: '   ' }),
    });
    assert.equal(bad.status, 400);
    const good = await fetch(`http://127.0.0.1:${port}/todos`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ title: 'Ship Cloud IDE' }),
    });
    assert.equal(good.status, 201);
  } finally { srv.close(); }
});
"#;

    PackagedTemplate {
        workspace_zip: pack_files(files),
        hidden_tests: vec![("hidden.grade.test.js".to_string(), hidden_test.to_string())],
    }
}

/// Complex full-stack assessment with Frontend UI, REST Backend, SQLite DB (`node:sqlite`),
/// 10 public tests + 10 isolated hidden grading tests = 20 total tests.
fn build_shopsphere_fullstack_sqlite() -> PackagedTemplate {
    let readme = r#"# Bugfix: ShopSphere Full-Stack Storefront, API & SQLite DB

There are bugs across the **Frontend (`public/app.js`)**, **Backend (`src/server.js`)**, and **Database (`src/db.js`)** layers of this full-stack E-Commerce application. Your task is to debug and fix them so all public and hidden checks pass.

## Bug Description
- Users can currently rate products in `POST /api/products/:id/reviews` **even without purchasing the product**, harming rating integrity.
- Product price filtering (`maxPrice`) and stock filtering (`inStock=true`) in `src/db.js` return wrong items.
- Order checkout (`createOrder`) lacks atomic stock guards (allowing negative inventory) and coupon `SAVE20` applies a flat deduction instead of a 20% discount while invalid coupon codes are ignored.
- `GET /api/health` currently reports `503 degraded` instead of `200 ok`.
- In `public/app.js`, the rating bar only renders `3` stars instead of `5` stars with hover preview and clear `405` error messaging.

## Steps to Reproduce
1. Log in as non-purchaser `bob@shop.dev` (password: `user123`) vs purchaser `alice@shop.dev` (password: `user123`).
2. Try submitting a star rating on Product `#1` (`Mechanical Keyboard`), or run **Run Tests** (`node --test test/public.test.js`).
3. Start **Preview** (`node server.js`) to inspect the full Storefront UI backed by SQLite (`data/shop.sqlite`).

## Expected Behavior
- `GET /api/health` returns `200` with `{ "status": "ok", "database": "connected" }`.
- `POST /api/products/:id/reviews` allows verified purchasers (`201`) and rejects non-purchasers with `405`:
  `"You are not allowed to rate this product without purchasing it"`.
- Orders execute inside a SQLite transaction, prevent negative stock (`409`), apply `SAVE20` as 20% off (`400` on unknown coupons), and reject empty/invalid carts (`400`).
- Frontend `public/app.js` renders 5 interactive hover stars and surfaces error banners.
"#;

    let package_json = r#"{
  "name": "shopsphere-fullstack-sqlite",
  "version": "1.0.0",
  "scripts": {
    "start": "node server.js",
    "dev": "node server.js",
    "test": "node --no-warnings --test test/public.test.js"
  }
}
"#;

    let package_lock = r#"{
  "name": "shopsphere-fullstack-sqlite",
  "version": "1.0.0",
  "lockfileVersion": 3
}
"#;

    let root_entry = r#"const path = require('node:path');
const { createServer } = require('./src/server.js');

if (require.main === module) {
  const port = Number(process.env.PORT || 3000);
  const host = process.env.HOST || '0.0.0.0';
  const dbPath = process.env.DB_PATH || path.join(__dirname, 'data', 'shop.sqlite');
  const { server } = createServer({ dbPath });
  server.listen(port, host, () => {
    console.log(`ShopSphere Full-Stack listening on http://${host}:${port}`);
  });
}

module.exports = { createServer };
"#;

    let schema_sql = r#"-- ShopSphere Relational Database Schema (SQLite)
-- This file is locked read-only by the assessment environment.

PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS users (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  email TEXT NOT NULL UNIQUE,
  password TEXT NOT NULL,
  name TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS products (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  category TEXT NOT NULL,
  price_cents INTEGER NOT NULL CHECK (price_cents >= 0),
  stock INTEGER NOT NULL,
  description TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS orders (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id INTEGER NOT NULL REFERENCES users(id),
  coupon_code TEXT,
  discount_cents INTEGER NOT NULL DEFAULT 0,
  total_cents INTEGER NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS order_items (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  order_id INTEGER NOT NULL REFERENCES orders(id) ON DELETE CASCADE,
  product_id INTEGER NOT NULL REFERENCES products(id),
  quantity INTEGER NOT NULL CHECK (quantity > 0),
  unit_price_cents INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS reviews (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  product_id INTEGER NOT NULL REFERENCES products(id),
  user_id INTEGER NOT NULL REFERENCES users(id),
  rating INTEGER NOT NULL CHECK (rating BETWEEN 1 AND 5),
  comment TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS coupons (
  code TEXT PRIMARY KEY,
  percent_off INTEGER NOT NULL,
  active INTEGER NOT NULL DEFAULT 1
);

CREATE INDEX IF NOT EXISTS idx_orders_user_id ON orders(user_id);
CREATE INDEX IF NOT EXISTS idx_order_items_order_product ON order_items(order_id, product_id);
CREATE INDEX IF NOT EXISTS idx_reviews_product_id ON reviews(product_id);
"#;

    let seed_sql = r#"-- Initial Seed Data for ShopSphere Storefront (Read-Only Reference)

INSERT INTO users (id, email, password, name) VALUES
  (1, 'alice@shop.dev', 'user123', 'Alice Purchaser'),
  (2, 'bob@shop.dev', 'user123', 'Bob Browser');

INSERT INTO products (id, name, category, price_cents, stock, description) VALUES
  (1, 'Mechanical Keyboard', 'Peripherals', 8900, 12, 'Tactile hot-swap aluminum 75% keyboard'),
  (2, 'USB-C Dock Pro', 'Accessories', 4900, 8, '10Gbps dual-4K travel hub'),
  (3, '4K OLED Monitor', 'Displays', 59900, 3, '27-inch calibrated HDR display'),
  (4, 'Limited Desk Mat', 'Accessories', 2900, 0, 'Out of stock collector edition');

INSERT INTO coupons (code, percent_off, active) VALUES
  ('SAVE20', 20, 1),
  ('OLD50', 50, 0);

-- Verified purchase for Alice on product #1 (Mechanical Keyboard)
INSERT INTO orders (id, user_id, coupon_code, discount_cents, total_cents, created_at) VALUES
  (1, 1, NULL, 0, 8900, '2026-01-01T00:00:00.000Z');

INSERT INTO order_items (order_id, product_id, quantity, unit_price_cents) VALUES
  (1, 1, 1, 8900);
"#;

    let db_js = r#"const fs = require('node:fs');
const path = require('node:path');
const { DatabaseSync } = require('node:sqlite');

function initDatabase(dbPath) {
  if (dbPath !== ':memory:') {
    fs.mkdirSync(path.dirname(dbPath), { recursive: true });
  }
  const db = new DatabaseSync(dbPath);
  const dbDir = path.join(__dirname, '..', 'db');
  const schemaSql = fs.readFileSync(path.join(dbDir, 'schema.sql'), 'utf8');
  db.exec(schemaSql);

  const userCount = db.prepare('SELECT COUNT(*) AS c FROM users').get().c;
  if (userCount === 0) {
    const seedSql = fs.readFileSync(path.join(dbDir, 'seed.sql'), 'utf8');
    db.exec(seedSql);
  }

  return db;
}

function listProducts(db, filters = {}) {
  const rows = db.prepare(`
    SELECT p.*,
      COALESCE((SELECT ROUND(AVG(r.rating), 2) FROM reviews r WHERE r.product_id = p.id), 0) AS avg_rating,
      (SELECT COUNT(*) FROM reviews r WHERE r.product_id = p.id) AS review_count
    FROM products p
    ORDER BY p.id ASC
  `).all();

  return rows.filter((p) => {
    if (filters.q) {
      const q = String(filters.q).toLowerCase();
      if (!p.name.toLowerCase().includes(q) && !p.category.toLowerCase().includes(q)) {
        return false;
      }
    }
    // BUG 1: Ignores inStock=true filter and compares maxPrice against cents instead of dollars (maxPrice * 100)
    if (filters.maxPrice !== undefined && filters.maxPrice !== null && filters.maxPrice !== '') {
      if (p.price_cents > Number(filters.maxPrice)) {
        return false;
      }
    }
    return true;
  });
}

function createOrder(db, { userId, items, couponCode }) {
  if (!Array.isArray(items) || items.length === 0) {
    const err = new Error('Cart items are required');
    err.status = 400;
    throw err;
  }

  let subtotalCents = 0;
  for (const item of items) {
    const qty = Number(item.quantity);
    if (!Number.isInteger(qty) || qty <= 0) {
      const err = new Error('Invalid item quantity');
      err.status = 400;
      throw err;
    }
    const product = db.prepare('SELECT id, name, price_cents, stock FROM products WHERE id = ?').get(Number(item.productId));
    if (!product) {
      const err = new Error(`Product ${item.productId} not found`);
      err.status = 404;
      throw err;
    }
    // BUG 2: Missing stock sufficiency check (allows negative stock on over-ordering)
    subtotalCents += product.price_cents * qty;
  }

  let discountCents = 0;
  if (couponCode) {
    const coupon = db.prepare('SELECT * FROM coupons WHERE code = ?').get(String(couponCode).trim().toUpperCase());
    if (coupon && coupon.active === 1) {
      // BUG 3: Deducts fixed 2000 cents instead of percentage (Math.round(subtotalCents * coupon.percent_off / 100))
      discountCents = 2000;
    }
    // BUG 3b: Silently accepts unknown or inactive coupons instead of throwing 400
  }

  const totalCents = Math.max(0, subtotalCents - discountCents);

  db.exec('BEGIN');
  try {
    const ord = db.prepare(
      'INSERT INTO orders (user_id, coupon_code, discount_cents, total_cents, created_at) VALUES (?, ?, ?, ?, ?)'
    ).run(userId, couponCode || null, discountCents, totalCents, new Date().toISOString());

    for (const item of items) {
      const prod = db.prepare('SELECT price_cents FROM products WHERE id = ?').get(Number(item.productId));
      db.prepare('UPDATE products SET stock = stock - ? WHERE id = ?').run(Number(item.quantity), Number(item.productId));
      db.prepare(
        'INSERT INTO order_items (order_id, product_id, quantity, unit_price_cents) VALUES (?, ?, ?, ?)'
      ).run(ord.lastInsertRowid, Number(item.productId), Number(item.quantity), prod.price_cents);
    }
    db.exec('COMMIT');
    return db.prepare('SELECT * FROM orders WHERE id = ?').get(ord.lastInsertRowid);
  } catch (e) {
    db.exec('ROLLBACK');
    throw e;
  }
}

function hasUserPurchasedProduct(db, userId, productId) {
  const row = db.prepare(`
    SELECT 1 AS found
    FROM orders o
    JOIN order_items oi ON oi.order_id = o.id
    WHERE o.user_id = ? AND oi.product_id = ?
    LIMIT 1
  `).get(userId, productId);
  return Boolean(row);
}

function getAnalyticsSummary(db) {
  const totals = db.prepare(
    'SELECT COUNT(*) AS order_count, COALESCE(SUM(total_cents), 0) AS revenue_cents FROM orders'
  ).get();
  const top = db.prepare(`
    SELECT p.id, p.name, SUM(oi.quantity) AS units_sold
    FROM order_items oi
    JOIN products p ON p.id = oi.product_id
    GROUP BY p.id, p.name
    ORDER BY units_sold DESC, p.id ASC
    LIMIT 1
  `).get();
  return {
    orderCount: totals.order_count,
    revenueCents: totals.revenue_cents,
    topProduct: top || null,
  };
}

module.exports = {
  initDatabase,
  listProducts,
  createOrder,
  hasUserPurchasedProduct,
  getAnalyticsSummary,
};
"#;

    let server_js = r#"const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');
const {
  initDatabase,
  listProducts,
  createOrder,
  hasUserPurchasedProduct,
  getAnalyticsSummary,
} = require('./db.js');

function sendJson(res, status, payload) {
  res.writeHead(status, { 'Content-Type': 'application/json; charset=utf-8' });
  res.end(JSON.stringify(payload));
}

async function readJsonBody(req) {
  let raw = '';
  for await (const chunk of req) raw += chunk;
  if (!raw.trim()) return {};
  return JSON.parse(raw);
}

function createServer({ dbPath = ':memory:' } = {}) {
  const db = initDatabase(dbPath);
  const publicDir = path.join(__dirname, '..', 'public');
  const sessions = new Map();

  function authenticate(req) {
    const auth = req.headers.authorization || '';
    const token = auth.startsWith('Bearer ') ? auth.slice(7).trim() : '';
    if (!token || !sessions.has(token)) return null;
    return sessions.get(token);
  }

  const server = http.createServer(async (req, res) => {
    try {
    const url = new URL(req.url, 'http://localhost');
    const p = url.pathname;

    // Serve Storefront Frontend static assets
    if (req.method === 'GET' && p === '/') {
      const html = fs.readFileSync(path.join(publicDir, 'index.html'), 'utf8');
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      res.end(html);
      return;
    }
    if (req.method === 'GET' && p === '/app.js') {
      const js = fs.readFileSync(path.join(publicDir, 'app.js'), 'utf8');
      res.writeHead(200, { 'Content-Type': 'application/javascript; charset=utf-8' });
      res.end(js);
      return;
    }
    if (req.method === 'GET' && p === '/styles.css') {
      const css = fs.readFileSync(path.join(publicDir, 'styles.css'), 'utf8');
      res.writeHead(200, { 'Content-Type': 'text/css; charset=utf-8' });
      res.end(css);
      return;
    }

    // BUG 4: Returns 503 degraded instead of 200 ok + database: 'connected'
    if (req.method === 'GET' && p === '/api/health') {
      sendJson(res, 503, { status: 'degraded', database: 'unknown' });
      return;
    }

    if (req.method === 'POST' && p === '/api/auth/login') {
      const body = await readJsonBody(req);
      const user = db.prepare('SELECT id, email, name, password FROM users WHERE email = ?')
        .get(String(body.email || '').trim().toLowerCase());
      if (!user || user.password !== String(body.password || '')) {
        sendJson(res, 401, { message: 'Invalid email or password' });
        return;
      }
      const token = `tok-${user.id}-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
      sessions.set(token, { id: user.id, email: user.email, name: user.name });
      sendJson(res, 200, { token, user: { id: user.id, email: user.email, name: user.name } });
      return;
    }

    if (req.method === 'GET' && p === '/api/products') {
      const products = listProducts(db, {
        q: url.searchParams.get('q') || '',
        inStock: url.searchParams.get('inStock') === 'true',
        maxPrice: url.searchParams.get('maxPrice'),
      });
      sendJson(res, 200, { products });
      return;
    }

    if (req.method === 'POST' && p === '/api/orders') {
      const user = authenticate(req);
      if (!user) {
        sendJson(res, 401, { message: 'Authentication required' });
        return;
      }
      try {
        const body = await readJsonBody(req);
        const order = createOrder(db, {
          userId: user.id,
          items: body.items,
          couponCode: body.couponCode,
        });
        sendJson(res, 201, { order });
      } catch (err) {
        sendJson(res, err.status || 400, { message: err.message });
      }
      return;
    }

    const reviewMatch = p.match(/^\/api\/products\/(\d+)\/reviews$/);
    if (reviewMatch && req.method === 'GET') {
      const productId = Number(reviewMatch[1]);
      const reviews = db.prepare(`
        SELECT r.id, r.rating, r.comment, r.created_at, u.name AS author_name
        FROM reviews r JOIN users u ON u.id = r.user_id
        WHERE r.product_id = ?
        ORDER BY r.id DESC
      `).all(productId);
      sendJson(res, 200, { reviews });
      return;
    }

    if (reviewMatch && req.method === 'POST') {
      const user = authenticate(req);
      if (!user) {
        sendJson(res, 401, { message: 'Authentication required' });
        return;
      }
      const productId = Number(reviewMatch[1]);
      const product = db.prepare('SELECT id FROM products WHERE id = ?').get(productId);
      if (!product) {
        sendJson(res, 404, { message: 'Product not found' });
        return;
      }
      const body = await readJsonBody(req);
      // BUG 5: Allows unpurchased rating! Missing hasUserPurchasedProduct(db, user.id, productId) -> 405 check
      // BUG 6: Missing integer rating validation (must be 1..5)
      const _unusedCheck = typeof hasUserPurchasedProduct;
      const inserted = db.prepare(
        'INSERT INTO reviews (product_id, user_id, rating, comment, created_at) VALUES (?, ?, ?, ?, ?)'
      ).run(productId, user.id, Number(body.rating), String(body.comment || ''), new Date().toISOString());
      const review = db.prepare('SELECT * FROM reviews WHERE id = ?').get(inserted.lastInsertRowid);
      sendJson(res, 201, { review });
      return;
    }

    if (req.method === 'GET' && p === '/api/analytics/summary') {
      sendJson(res, 200, getAnalyticsSummary(db));
      return;
    }

    sendJson(res, 404, { message: 'Route not found' });
    } catch (err) {
      console.error('[ShopSphere Request Error]', err);
      if (!res.headersSent) {
        sendJson(res, err?.status || 500, {
          message: err?.message || 'Internal Server Error',
        });
      }
    }
  });

  return { server, db };
}

module.exports = { createServer };
"#;

    let index_html = r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>ShopSphere Full-Stack Storefront</title>
    <link rel="stylesheet" href="styles.css" />
  </head>
  <body>
    <div id="app">
      <header class="topbar">
        <div>
          <h1>ShopSphere Storefront</h1>
          <span class="sub">Full-Stack E-Commerce • SQLite DB • Rating &amp; Order Flow</span>
        </div>
        <div id="auth-bar" class="auth-bar">
          <button id="login-alice" type="button">Login Purchaser (alice@shop.dev)</button>
          <button id="login-bob" type="button">Login Non-Purchaser (bob@shop.dev)</button>
          <span id="current-user">Not signed in</span>
        </div>
      </header>

      <div id="error-banner" class="error-banner hidden" role="alert"></div>

      <section class="toolbar">
        <input id="search-input" placeholder="Search products..." />
        <label><input id="instock-toggle" type="checkbox" /> In stock only</label>
        <input id="maxprice-input" type="number" placeholder="Max price ($)" />
        <button id="apply-filters" type="button">Filter</button>
      </section>

      <main class="grid">
        <section id="catalog" class="catalog"></section>
        <aside class="panel">
          <h3>Active Checkout</h3>
          <div id="cart-info">Select a product to buy or rate.</div>
          <input id="coupon-input" placeholder="Coupon (e.g. SAVE20)" />
          <button id="checkout-btn" type="button">Place Order (1 unit)</button>

          <hr />
          <h3>Rate Selected Product</h3>
          <div id="rating-stars" class="stars" aria-label="Product Rating"></div>
          <textarea id="review-comment" rows="2" placeholder="Write your review..."></textarea>
          <button id="submit-review-btn" type="button">Submit Review</button>
          <div id="analytics-box" class="analytics"></div>
        </aside>
      </main>
    </div>
    <script src="app.js"></script>
  </body>
</html>
"#;

    let styles_css = r#"body {
  margin: 0;
  font-family: Inter, system-ui, sans-serif;
  background: #0d1117;
  color: #e6edf3;
}
.topbar {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 14px 20px;
  border-bottom: 1px solid #30363d;
  background: #161b22;
}
.topbar h1 { margin: 0; font-size: 1.15rem; }
.sub { color: #8b949e; font-size: 0.8rem; }
.auth-bar { display: flex; gap: 8px; align-items: center; }
button {
  background: #238636;
  color: #fff;
  border: none;
  border-radius: 6px;
  padding: 7px 11px;
  cursor: pointer;
  font-weight: 600;
}
.error-banner {
  margin: 12px 20px;
  padding: 10px 14px;
  background: #2d1619;
  border: 1px solid #f85149;
  color: #ffb4a9;
  border-radius: 6px;
}
.hidden { display: none; }
.toolbar { display: flex; gap: 10px; padding: 14px 20px; align-items: center; }
input, textarea {
  background: #161b22;
  color: #e6edf3;
  border: 1px solid #30363d;
  border-radius: 6px;
  padding: 7px 10px;
}
.grid { display: grid; grid-template-columns: 1.5fr 1fr; gap: 18px; padding: 0 20px 20px; }
.catalog { display: grid; grid-template-columns: repeat(auto-fill, minmax(220px, 1fr)); gap: 12px; }
.card, .panel {
  background: #161b22;
  border: 1px solid #30363d;
  border-radius: 8px;
  padding: 14px;
}
.stars { display: flex; gap: 6px; margin: 8px 0; }
.star-btn { background: #21262d; font-size: 18px; padding: 4px 8px; }
.star-btn.active { color: #f7df1e; }
.analytics { margin-top: 14px; font-size: 0.85rem; color: #8b949e; }
"#;

    let app_js = r#"let authToken = null;
let selectedProductId = 1;
let selectedRating = 5;
let hoverRating = 0;

function showBanner(msg, isError = true) {
  const el = document.getElementById('error-banner');
  if (!el) return;
  el.textContent = msg;
  el.classList.remove('hidden');
  el.style.borderColor = isError ? '#f85149' : '#2ea043';
}

function handleHoverStar(value) {
  hoverRating = value;
  renderStars();
}

function renderStars() {
  const host = document.getElementById('rating-stars');
  if (!host) return;
  host.innerHTML = '';
  // BUG 7: Renders only 3 stars instead of 5 stars (maxStars should be 5)
  const maxStars = 3;
  const activeCount = hoverRating || selectedRating;
  for (let i = 1; i <= maxStars; i++) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `star-btn ${i <= activeCount ? 'active' : ''}`;
    btn.dataset.testid = 'rating-icon';
    btn.textContent = i <= activeCount ? '★' : '☆';
    btn.onmouseenter = () => handleHoverStar(i);
    btn.onmouseleave = () => handleHoverStar(0);
    btn.onclick = () => { selectedRating = i; renderStars(); };
    host.appendChild(btn);
  }
}

async function login(email) {
  const res = await fetch('api/auth/login', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ email, password: 'user123' }),
  });
  const data = await res.json();
  if (!res.ok) return showBanner(data.message || 'Login failed');
  authToken = data.token;
  document.getElementById('current-user').textContent = `Signed in: ${data.user.email}`;
  showBanner(`Logged in as ${data.user.email}`, false);
}

async function loadProducts() {
  const q = document.getElementById('search-input')?.value || '';
  const inStock = document.getElementById('instock-toggle')?.checked ? 'true' : 'false';
  const maxPrice = document.getElementById('maxprice-input')?.value || '';
  const params = new URLSearchParams({ q, inStock, maxPrice });
  const res = await fetch(`api/products?${params.toString()}`);
  const data = await res.json();
  const root = document.getElementById('catalog');
  if (!root) return;
  root.innerHTML = data.products.map((p) => `
    <div class="card" onclick="selectProduct(${p.id})">
      <strong>${p.name}</strong>
      <div>$${(p.price_cents / 100).toFixed(2)} • Stock: ${p.stock}</div>
      <div>Rating: ${p.avg_rating || 'New'} (${p.review_count})</div>
    </div>
  `).join('');
}

window.selectProduct = (id) => {
  selectedProductId = id;
  document.getElementById('cart-info').textContent = `Selected Product #${id}`;
};

async function submitOrder() {
  const couponCode = document.getElementById('coupon-input')?.value || '';
  const res = await fetch('api/orders', {
    method: 'POST',
    headers: {
      'content-type': 'application/json',
      ...(authToken ? { authorization: `Bearer ${authToken}` } : {}),
    },
    body: JSON.stringify({ items: [{ productId: selectedProductId, quantity: 1 }], couponCode }),
  });
  const data = await res.json();
  if (!res.ok) return showBanner(data.message || 'Checkout failed', true);
  showBanner(`Order #${data.order.id} placed ($${(data.order.total_cents / 100).toFixed(2)})`, false);
  await loadProducts();
  await loadAnalytics();
}

async function submitReview() {
  const comment = document.getElementById('review-comment')?.value || '';
  const res = await fetch(`api/products/${selectedProductId}/reviews`, {
    method: 'POST',
    headers: {
      'content-type': 'application/json',
      ...(authToken ? { authorization: `Bearer ${authToken}` } : {}),
    },
    body: JSON.stringify({ rating: selectedRating, comment }),
  });
  const data = await res.json();
  if (!res.ok) return showBanner(data.message || 'Unable to submit review', true);
  showBanner('Review saved to SQLite database', false);
  await loadProducts();
}

async function loadAnalytics() {
  const res = await fetch('api/analytics/summary');
  const data = await res.json();
  const box = document.getElementById('analytics-box');
  if (box) {
    box.textContent = `Orders: ${data.orderCount} | Revenue: $${(data.revenueCents / 100).toFixed(2)}`;
  }
}

if (typeof document !== 'undefined') {
  document.getElementById('login-alice')?.addEventListener('click', () => void login('alice@shop.dev'));
  document.getElementById('login-bob')?.addEventListener('click', () => void login('bob@shop.dev'));
  document.getElementById('apply-filters')?.addEventListener('click', () => void loadProducts());
  document.getElementById('checkout-btn')?.addEventListener('click', () => void submitOrder());
  document.getElementById('submit-review-btn')?.addEventListener('click', () => void submitReview());
  renderStars();
  void loadProducts();
  void loadAnalytics();
}

if (typeof module !== 'undefined') {
  module.exports = { renderStars, handleHoverStar, submitOrder, submitReview };
}
"#;

    let public_tests = r#"const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { createServer } = require('../src/server.js');

async function startTestApp() {
  const { server, db } = createServer({ dbPath: ':memory:' });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const baseUrl = `http://127.0.0.1:${server.address().port}`;
  return { server, db, baseUrl };
}

test('frontend: GET / serves Storefront HTML shell', async () => {
  const { server, baseUrl } = await startTestApp();
  try {
    const res = await fetch(`${baseUrl}/`);
    assert.equal(res.status, 200);
    const html = await res.text();
    assert.match(html, /ShopSphere Storefront/);
    assert.match(html, /id="rating-stars"/);
  } finally { server.close(); }
});

test('frontend: GET /app.js and /styles.css serve storefront assets', async () => {
  const { server, baseUrl } = await startTestApp();
  try {
    const js = await fetch(`${baseUrl}/app.js`);
    const css = await fetch(`${baseUrl}/styles.css`);
    assert.equal(js.status, 200);
    assert.equal(css.status, 200);
  } finally { server.close(); }
});

test('frontend: rating widget renders 5 interactive stars', () => {
  const src = fs.readFileSync(path.join(__dirname, '..', 'public', 'app.js'), 'utf8');
  assert.match(src, /const maxStars\s*=\s*5/, 'Expected rating widget to render 5 stars');
});

test('backend: GET /api/health returns 200 ok with database connected', async () => {
  const { server, baseUrl } = await startTestApp();
  try {
    const res = await fetch(`${baseUrl}/api/health`);
    assert.equal(res.status, 200);
    const body = await res.json();
    assert.equal(body.status, 'ok');
    assert.equal(body.database, 'connected');
  } finally { server.close(); }
});

test('db: GET /api/products returns seeded SQLite catalog', async () => {
  const { server, baseUrl } = await startTestApp();
  try {
    const res = await fetch(`${baseUrl}/api/products`);
    assert.equal(res.status, 200);
    const body = await res.json();
    assert.equal(body.products.length, 4);
    assert.equal(body.products[0].name, 'Mechanical Keyboard');
  } finally { server.close(); }
});

test('db: GET /api/products?inStock=true&maxPrice=100 filters stock and dollar price', async () => {
  const { server, baseUrl } = await startTestApp();
  try {
    const res = await fetch(`${baseUrl}/api/products?inStock=true&maxPrice=100`);
    assert.equal(res.status, 200);
    const body = await res.json();
    assert.equal(body.products.length, 2);
    assert.ok(body.products.every((p) => p.stock > 0 && p.price_cents <= 10000));
  } finally { server.close(); }
});

test('auth: POST /api/auth/login succeeds for valid user and rejects wrong password', async () => {
  const { server, baseUrl } = await startTestApp();
  try {
    const bad = await fetch(`${baseUrl}/api/auth/login`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ email: 'alice@shop.dev', password: 'wrong' }),
    });
    assert.equal(bad.status, 401);

    const good = await fetch(`${baseUrl}/api/auth/login`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ email: 'alice@shop.dev', password: 'user123' }),
    });
    assert.equal(good.status, 200);
    const data = await good.json();
    assert.ok(data.token);
  } finally { server.close(); }
});

test('db+backend: POST /api/orders creates order (201) and decrements stock', async () => {
  const { server, baseUrl } = await startTestApp();
  try {
    const loginRes = await fetch(`${baseUrl}/api/auth/login`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ email: 'bob@shop.dev', password: 'user123' }),
    });
    const { token } = await loginRes.json();
    const orderRes = await fetch(`${baseUrl}/api/orders`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ items: [{ productId: 2, quantity: 2 }] }),
    });
    assert.equal(orderRes.status, 201);
    const { products } = await (await fetch(`${baseUrl}/api/products`)).json();
    const dock = products.find((p) => p.id === 2);
    assert.equal(dock.stock, 6);
  } finally { server.close(); }
});

test('backend+db: POST /api/products/1/reviews allows verified purchaser alice@shop.dev', async () => {
  const { server, baseUrl } = await startTestApp();
  try {
    const { token } = await (await fetch(`${baseUrl}/api/auth/login`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ email: 'alice@shop.dev', password: 'user123' }),
    })).json();
    const res = await fetch(`${baseUrl}/api/products/1/reviews`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ rating: 5, comment: 'Great tactile keys!' }),
    });
    assert.equal(res.status, 201);
  } finally { server.close(); }
});

test('backend+db: POST /api/products/1/reviews blocks non-purchaser bob@shop.dev with 405', async () => {
  const { server, baseUrl } = await startTestApp();
  try {
    const { token } = await (await fetch(`${baseUrl}/api/auth/login`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ email: 'bob@shop.dev', password: 'user123' }),
    })).json();
    const res = await fetch(`${baseUrl}/api/products/1/reviews`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ rating: 1, comment: 'Never bought it' }),
    });
    assert.equal(res.status, 405);
    const body = await res.json();
    assert.equal(body.message, 'You are not allowed to rate this product without purchasing it');
  } finally { server.close(); }
});
"#;

    let hidden_tests = r#"const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { createServer } = require('./src/server.js');

async function startHiddenApp(dbPath = ':memory:') {
  const { server, db } = createServer({ dbPath });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const baseUrl = `http://127.0.0.1:${server.address().port}`;
  return { server, db, baseUrl };
}

async function loginAs(baseUrl, email) {
  const res = await fetch(`${baseUrl}/api/auth/login`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ email, password: 'user123' }),
  });
  return (await res.json()).token;
}

test('hidden-db: orders and reviews persist across SQLite restart', async () => {
  const dbPath = path.join(os.tmpdir(), `shop-persist-${Date.now()}.sqlite`);
  let app1 = await startHiddenApp(dbPath);
  try {
    const token = await loginAs(app1.baseUrl, 'alice@shop.dev');
    const r = await fetch(`${app1.baseUrl}/api/products/1/reviews`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ rating: 4, comment: 'Durable build' }),
    });
    assert.equal(r.status, 201);
  } finally {
    app1.db.close();
    app1.server.close();
  }

  const app2 = await startHiddenApp(dbPath);
  try {
    const res = await fetch(`${app2.baseUrl}/api/products/1/reviews`);
    const body = await res.json();
    assert.equal(body.reviews.length, 1);
    assert.equal(body.reviews[0].comment, 'Durable build');
  } finally {
    app2.db.close();
    app2.server.close();
    fs.rmSync(dbPath, { force: true });
  }
});

test('hidden-db: over-ordering stock rejects with 409 and avoids negative stock', async () => {
  const { server, baseUrl } = await startHiddenApp();
  try {
    const token = await loginAs(baseUrl, 'bob@shop.dev');
    const res = await fetch(`${baseUrl}/api/orders`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ items: [{ productId: 3, quantity: 99 }] }),
    });
    assert.equal(res.status, 409);
    const { products } = await (await fetch(`${baseUrl}/api/products`)).json();
    const mon = products.find((p) => p.id === 3);
    assert.equal(mon.stock, 3);
  } finally { server.close(); }
});

test('hidden-db: empty items or zero quantity rejected with 400', async () => {
  const { server, baseUrl } = await startHiddenApp();
  try {
    const token = await loginAs(baseUrl, 'bob@shop.dev');
    const emptyRes = await fetch(`${baseUrl}/api/orders`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ items: [] }),
    });
    assert.equal(emptyRes.status, 400);
    const zeroQty = await fetch(`${baseUrl}/api/orders`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ items: [{ productId: 1, quantity: 0 }] }),
    });
    assert.equal(zeroQty.status, 400);
  } finally { server.close(); }
});

test('hidden-backend: coupon SAVE20 applies 20% discount accurately', async () => {
  const { server, baseUrl } = await startHiddenApp();
  try {
    const token = await loginAs(baseUrl, 'bob@shop.dev');
    const res = await fetch(`${baseUrl}/api/orders`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ items: [{ productId: 1, quantity: 1 }], couponCode: 'SAVE20' }),
    });
    assert.equal(res.status, 201);
    const { order } = await res.json();
    assert.equal(order.discount_cents, 1780);
    assert.equal(order.total_cents, 7120);
  } finally { server.close(); }
});

test('hidden-backend: invalid or inactive coupon returns 400', async () => {
  const { server, baseUrl } = await startHiddenApp();
  try {
    const token = await loginAs(baseUrl, 'bob@shop.dev');
    const bad = await fetch(`${baseUrl}/api/orders`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ items: [{ productId: 1, quantity: 1 }], couponCode: 'FAKECODE' }),
    });
    assert.equal(bad.status, 400);
    const old = await fetch(`${baseUrl}/api/orders`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ items: [{ productId: 1, quantity: 1 }], couponCode: 'OLD50' }),
    });
    assert.equal(old.status, 400);
  } finally { server.close(); }
});

test('hidden-backend: rating out of bounds returns 400', async () => {
  const { server, baseUrl } = await startHiddenApp();
  try {
    const token = await loginAs(baseUrl, 'alice@shop.dev');
    const r0 = await fetch(`${baseUrl}/api/products/1/reviews`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ rating: 6, comment: 'Too high' }),
    });
    assert.equal(r0.status, 400);
    const rFloat = await fetch(`${baseUrl}/api/products/1/reviews`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ rating: 3.5, comment: 'Non integer' }),
    });
    assert.equal(rFloat.status, 400);
  } finally { server.close(); }
});

test('hidden-auth: unauthenticated POST /orders and POST /reviews return 401', async () => {
  const { server, baseUrl } = await startHiddenApp();
  try {
    const ord = await fetch(`${baseUrl}/api/orders`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ items: [{ productId: 1, quantity: 1 }] }),
    });
    assert.equal(ord.status, 401);
    const rev = await fetch(`${baseUrl}/api/products/1/reviews`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ rating: 5, comment: 'No auth' }),
    });
    assert.equal(rev.status, 401);
  } finally { server.close(); }
});

test('hidden-db: average rating aggregates accurately after multiple reviews', async () => {
  const { server, baseUrl } = await startHiddenApp();
  try {
    const tAlice = await loginAs(baseUrl, 'alice@shop.dev');
    await fetch(`${baseUrl}/api/products/1/reviews`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${tAlice}` },
      body: JSON.stringify({ rating: 5, comment: 'Awesome' }),
    });
    // Bob purchases product #1 first, then rates 3 -> avg should be 4.0
    const tBob = await loginAs(baseUrl, 'bob@shop.dev');
    await fetch(`${baseUrl}/api/orders`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${tBob}` },
      body: JSON.stringify({ items: [{ productId: 1, quantity: 1 }] }),
    });
    const revBob = await fetch(`${baseUrl}/api/products/1/reviews`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${tBob}` },
      body: JSON.stringify({ rating: 3, comment: 'Decent' }),
    });
    assert.equal(revBob.status, 201);
    const { products } = await (await fetch(`${baseUrl}/api/products`)).json();
    assert.equal(products[0].avg_rating, 4);
    assert.equal(products[0].review_count, 2);
  } finally { server.close(); }
});

test('hidden-analytics: GET /api/analytics/summary reflects real SQLite order and revenue totals', async () => {
  const { server, baseUrl } = await startHiddenApp();
  try {
    const token = await loginAs(baseUrl, 'bob@shop.dev');
    await fetch(`${baseUrl}/api/orders`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ items: [{ productId: 2, quantity: 2 }] }),
    });
    const summary = await (await fetch(`${baseUrl}/api/analytics/summary`)).json();
    assert.equal(summary.orderCount, 2);
    assert.equal(summary.revenueCents, 8900 + 9800);
    assert.equal(summary.topProduct.id, 2);
  } finally { server.close(); }
});

test('hidden-frontend: Storefront app.js wires hover star handler and 405 banner error handling', () => {
  const src = fs.readFileSync(path.join(__dirname, 'public', 'app.js'), 'utf8');
  assert.match(src, /handleHoverStar/);
  assert.match(src, /data\.message/);
  assert.match(src, /api\/products\/\$\{selectedProductId\}\/reviews/);
});
"#;

    let files: &[(&str, &str)] = &[
        ("README.md", readme),
        ("package.json", package_json),
        ("package-lock.json", package_lock),
        ("server.js", root_entry),
        ("db/schema.sql", schema_sql),
        ("db/seed.sql", seed_sql),
        ("src/db.js", db_js),
        ("src/server.js", server_js),
        ("public/index.html", index_html),
        ("public/styles.css", styles_css),
        ("public/app.js", app_js),
        ("test/public.test.js", public_tests),
    ];

    PackagedTemplate {
        workspace_zip: pack_files(files),
        hidden_tests: vec![("hidden.grade.test.js".to_string(), hidden_tests.to_string())],
    }
}
