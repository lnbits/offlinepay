use lnbits::extension::host as h;
use serde_json::{Value as V, json};
wit_bindgen::generate!({path:"wasm/offlinepay.wit",world:"offlinepay", generate_all});
type Res<T = V> = Result<T, &'static str>;
const APP: &str = "offlinepay";
const E: &str = "entries";
const O: &str = "orders";
fn id() -> String {
    h::random_id(&h::RandomIdRequest { prefix: "r".into() }).id
}
fn now() -> u64 {
    h::now().timestamp
}
fn text<'a>(v: &'a V, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("").trim()
}
fn field<'a>(v: &'a V, k: &str) -> Res<&'a str> {
    let t = text(v, k);
    if t.is_empty() || t.len() > 2000 {
        return Err("Missing or invalid field");
    }
    Ok(t)
}
fn num(v: &V, k: &str) -> u64 {
    v[k].as_u64()
        .or_else(|| text(v, k).parse().ok())
        .unwrap_or_default()
}
fn bounded(v: &V, k: &str, max: u64) -> Res<u64> {
    let n = num(v, k);
    if n == 0 || n > max {
        Err("Amount out of range")
    } else {
        Ok(n)
    }
}
fn tx<T>(f: impl FnOnce(&str) -> Res<T>) -> Res<T> {
    let t = h::storage_start_transaction();
    match f(&t.tx_id) {
        Ok(x) if h::storage_commit_transaction(&t).ok => Ok(x),
        Ok(_) => Err("Commit uncertain"),
        Err(e) => {
            h::storage_rollback_transaction(&t);
            Err(e)
        }
    }
}
fn decode(row: &V) -> Res {
    serde_json::from_str(text(row, "data_json")).map_err(|_| "Invalid record")
}
fn get(table: &str, key: &str, t: Option<&str>) -> Res {
    if key.is_empty() || key.len() > 128 {
        return Err("Invalid ID");
    }
    let r = h::storage_get(&h::StorageGetRequest {
        table: table.into(),
        id: key.into(),
        tx_id: t.map(Into::into),
    });
    decode(&serde_json::from_str(&r.data_json.ok_or("Not found")?).map_err(|_| "Invalid row")?)
}
fn put(table: &str, v: &V, t: Option<&str>) -> Res<()> {
    let mut row = json!({"id":field(v,"id")?,"wallet":text(v,"wallet"),"parent":text(v,"parent"),"data_json":v.to_string()});
    if table == E {
        row["active"] = v["active"].clone();
        row["title"] = v["title"].clone()
    }
    if table == O {
        row["request"] = v["request"].clone();
        row["created"] = v["created"].clone()
    }
    if !h::storage_set(&h::StorageSetRequest {
        table: table.into(),
        data_json: row.to_string(),
        tx_id: t.map(Into::into),
    })
    .ok
    {
        return Err("Storage failed");
    }
    Ok(())
}
fn change(table: &str, key: &str, f: impl FnOnce(&mut V) -> Res<()>) -> Res {
    tx(|t| {
        let mut v = get(table, key, Some(t))?;
        f(&mut v)?;
        put(table, &v, Some(t))?;
        Ok(v)
    })
}
fn rows(table: &str, filter: V, offset: u32, limit: u32) -> Res<(Vec<V>, u64)> {
    let r = h::storage_get_paginated(&h::StoragePaginatedRequest {
        table: table.into(),
        filters_json: filter.to_string(),
        search: String::new(),
        search_fields: vec![],
        sort_by: if table == O {
            "created"
        } else if table == E {
            "title"
        } else {
            "id"
        }
        .into(),
        descending: table == O,
        limit,
        offset,
        tx_id: None,
    });
    let page: Vec<V> = serde_json::from_str(&r.rows_json).map_err(|_| "Invalid list")?;
    Ok((page.iter().map(decode).collect::<Res<_>>()?, r.total))
}
fn wallet_list() -> Vec<V> {
    h::list_user_wallets(&h::WalletsRequest {
        wallet_type: Some("lightning".into()),
    })
    .wallets
    .into_iter()
    .filter(|w| w.receiving_ready)
    .map(|w| json!({"id":w.id,"name":w.name,"type":w.wallet_type,"ready":w.receiving_ready}))
    .collect()
}

const SHOPS: &str = "shops";
const PAGE: u32 = 20;
const DEFAULT_WORDS: &str = "albatross\nbison\nchicken\nduck\neagle\nflamingo\ngorilla\nhamster\niguana\njaguar\nkoala\nllama\nmacaroni penguin\nnumbat\noctopus\nplatypus\nquetzal\nrabbit\nsalmon\ntuna\nunicorn\nvulture\nwolf\nxenops\nyak\nzebra";
fn shop(wallet: &str) -> Res<Option<V>> {
    Ok(rows(SHOPS, json!({"wallet":wallet}), 0, 1)?.0.pop())
}
fn dashboard(v: V) -> Res {
    let wallets = wallet_list();
    let wallet = if text(&v, "wallet").is_empty() {
        wallets.first().map_or("", |w| text(w, "id"))
    } else {
        field(&v, "wallet")?
    };
    let mut result = json!({"entries":[],"orders":[],"wallets":wallets,"wallet":wallet,"defaultWords":DEFAULT_WORDS,"currencies":lnbits::extension::utils_currencies::list_currencies().currencies});
    if wallet.is_empty() {
        return Ok(result);
    }
    if !wallets.iter().any(|w| w["id"] == wallet) {
        return Err("Select an owned receiving wallet");
    }
    let (entries, count) = rows(
        E,
        json!({"wallet":wallet}),
        num(&v, "offset").min(1_000_000) as u32,
        PAGE,
    )?;
    let (mut orders, total) = rows(
        O,
        json!({"wallet":wallet}),
        num(&v, "salesOffset").min(1_000_000) as u32,
        PAGE,
    )?;
    for o in &mut orders {
        if let Some(obj) = o.as_object_mut() {
            if obj.get("status").and_then(V::as_str) != Some("issuing") {
                obj.remove("request");
            }
            obj.remove("pr");
        }
    }
    if let Some(mut settings) = shop(wallet)? {
        if let Some(obj) = settings.as_object_mut() {
            obj.remove("otp");
        }
        result["shop"] = settings;
    }
    result["entries"] = json!(entries);
    result["orders"] = json!(orders);
    result["itemsTotal"] = json!(count);
    result["ordersTotal"] = json!(total);
    Ok(result)
}
fn manage(v: V) -> Res {
    match text(&v, "action") {
        "settings" | "create" => {
            let wallet = field(&v, "wallet")?;
            if !wallet_list().iter().any(|w| w["id"] == wallet) {
                return Err("Select an owned receiving wallet");
            }
            let current = shop(wallet)?;
            let create = current.is_none();
            let mut s = current.unwrap_or_else(|| json!({"id":id(),"wallet":wallet}));
            if create || v["action"] == "settings" {
                configure(&mut s, &v)?;
                put(SHOPS, &s, None)?;
            }
            if v["action"] == "settings" {
                return Ok(json!({"saved":true}));
            }
            let origin = field(&v, "origin")?;
            let url = url::Url::parse(origin).map_err(|_| "Invalid origin")?;
            if url.origin().ascii_serialization() != origin
                || !(url.scheme() == "https"
                    || url.scheme() == "http"
                        && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
            {
                return Err("Use the LNbits HTTPS origin");
            }
            let mut e = json!({"id":id(),"parent":s["id"],"origin":origin,"wallet":wallet,"active":true,"created":now()});
            product(&mut e, &v)?;
            put(E, &e, None)?;
            Ok(e)
        }
        "edit" => {
            let mut e = get(E, field(&v, "id")?, None)?;
            product(&mut e, &v)?;
            put(E, &e, None)?;
            Ok(e)
        }
        "toggle" => change(E, field(&v, "id")?, |e| {
            e["active"] = json!(e["active"] != true);
            Ok(())
        }),
        "delete" => {
            let e = get(E, field(&v, "id")?, None)?;
            if !h::storage_delete(&h::StorageDeleteRequest {
                table: E.into(),
                id: field(&e, "id")?.into(),
                tx_id: None,
            })
            .ok
            {
                return Err("Delete failed");
            }
            Ok(json!({"deleted":true}))
        }
        "reconcile" => reconcile(&v),
        _ => Err("Unknown operation"),
    }
}
fn product(e: &mut V, v: &V) -> Res<()> {
    let title = field(v, "title")?;
    let description = text(v, "description");
    if title.len() > 128 || description.len() > 512 {
        return Err("Shorten the name or description");
    }
    let amount = v["amount"]
        .as_f64()
        .filter(|n| *n > 0.0 && *n <= 1e9)
        .ok_or("Invalid price")?;
    let currency = field(v, "currency")?.to_uppercase();
    if matches!(currency.as_str(), "SAT" | "SATS") {
        if amount.fract() != 0.0 {
            return Err("Use whole satoshis");
        }
    } else if !lnbits::extension::utils_currencies::list_currencies()
        .currencies
        .contains(&currency)
    {
        return Err("Unsupported currency");
    }
    let image = text(v, "image");
    if !image.is_empty() && !valid_image(image) {
        return Err("Use a small JPEG, PNG or HTTPS image link");
    }
    e["title"] = json!(title);
    e["description"] = json!(description);
    e["currency"] = json!(currency);
    e["amount"] = v["amount"].clone();
    e["image"] = json!(image);
    metadata(e)?;
    Ok(())
}
fn valid_image(image: &str) -> bool {
    if image.len() <= 2000 && image.starts_with("https://") {
        return url::Url::parse(image)
            .is_ok_and(|u| u.has_host() && u.username().is_empty() && u.password().is_none());
    }
    let Some((mime, data)) = image.split_once(',') else {
        return false;
    };
    matches!(mime, "data:image/jpeg;base64" | "data:image/png;base64")
        && !data.is_empty()
        && data.len() <= 7200
        && data
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}
fn metadata(e: &V) -> Res<String> {
    let description = if text(e, "description").is_empty() {
        text(e, "title")
    } else {
        text(e, "description")
    };
    let mut items = vec![json!(["text/plain", description])];
    if let Some((mime, data)) = text(e, "image")
        .strip_prefix("data:")
        .and_then(|i| i.split_once(','))
    {
        items.push(json!([mime, data]))
    }
    let raw = json!(items).to_string();
    if raw.len() > 8192 {
        return Err("Reduce the image or description size");
    }
    Ok(raw)
}
fn active(key: &str) -> Res {
    let e = get(E, key, None)?;
    if e["active"] != true {
        return Err("Disabled");
    }
    Ok(e)
}

fn public(e: &V) -> V {
    let mut out = json!({});
    for k in ["id", "title", "description", "amount", "currency", "image"] {
        if !e[k].is_null() {
            out[k] = e[k].clone()
        }
    }
    out
}
struct Port;
fn run(raw: String, f: fn(V) -> Res, lnurl: bool) -> String {
    let result = serde_json::from_str(&raw)
        .map_err(|_| "Invalid JSON")
        .and_then(f);
    let (status, body) = match result {
        Ok(x) => (200, x),
        Err(reason) if lnurl => (200, json!({"status":"ERROR","reason":reason})),
        Err(reason) => (400, json!({"detail":reason})),
    };
    json!({"status":status,"headers":{"cache-control":"private, no-store"},"body":body}).to_string()
}
impl Guest for Port {
    fn manage(s: String) -> String {
        run(s, manage, false)
    }
    fn dashboard(s: String) -> String {
        run(s, dashboard, false)
    }
    fn show(s: String) -> String {
        run(s, show, false)
    }
    fn submit(s: String) -> String {
        run(s, submit, false)
    }
    fn receipt(s: String) -> String {
        run(s, receipt, false)
    }
    fn quote(s: String) -> String {
        run(s, quote, true)
    }
    fn callback(s: String) -> String {
        run(s, callback, true)
    }
    fn settle(s: String) -> String {
        run(s, settle, false)
    }
}
export!(Port);
#[test]
fn public_data_omits_keys() {
    let row = json!({"title":"shop","secret":"redact","k1":"redact","wallet":"redact","access":"redact","privateKey":"redact"});
    assert_eq!(public(&row), json!({"title":"shop"}));
}
#[test]
fn rejects_bad_amounts() {
    for x in [
        json!({"n":-1}),
        json!({"n":0}),
        json!({"n":"NaN"}),
        json!({"n":101}),
    ] {
        assert!(bounded(&x, "n", 100).is_err())
    }
    assert_eq!(bounded(&json!({"n":"100"}), "n", 100), Ok(100));
}

fn configure(e: &mut V, v: &V) -> Res<()> {
    let method = match text(v, "method") {
        "" if !text(v, "otp").is_empty() => "totp",
        "" => "wordlist",
        mode => mode,
    };
    e["method"] = json!(method);
    e["otp"] = V::Null;
    e["words"] = V::Null;
    e["counter"] = json!(0);
    match method {
        "none" => Ok(()),
        "totp" => {
            otp_key(field(v, "otp")?)?;
            e["otp"] = json!(text(v, "otp"));
            Ok(())
        }
        "wordlist" => {
            let input = if v["words"].is_null() {
                DEFAULT_WORDS
            } else {
                field(v, "words")?
            };
            let words: Vec<&str> = if input.contains('\n') {
                input
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect()
            } else {
                input.split_whitespace().collect()
            };
            if words.len() < 2 || words.iter().any(|w| w.len() > 48) {
                return Err("Enter at least two confirmation words");
            }
            e["words"] = json!(words);
            Ok(())
        }
        _ => Err("Unknown confirmation method"),
    }
}
fn price(e: &V) -> Res<u64> {
    let amount = e["amount"].as_f64().ok_or("Invalid price")?;
    let currency = field(e, "currency")?;
    use lnbits::extension::utils_currencies as fx;
    let n = if matches!(currency, "SAT" | "SATS") {
        amount as u64
    } else {
        fx::fiat_to_sats(&fx::Conversion {
            currency: currency.into(),
            amount,
        })
        .amount_sat
    };
    if n == 0 || n > 21_000_000_000_000 {
        return Err("Invalid converted price");
    }
    Ok(n)
}
fn paid(e: &mut V, o: &mut V) -> Res<()> {
    if e["method"] == "none" {
        return Ok(());
    }
    if !text(e, "otp").is_empty() {
        o["code"] = json!(totp(field(e, "otp")?, now())?);
        return Ok(());
    }
    let words = e["words"].as_array().ok_or("Missing words")?;
    let idx = num(e, "counter") as usize % words.len();
    o["code"] = words[idx].clone();
    e["counter"] = json!(idx + 1);
    Ok(())
}
fn deliver(out: &mut V, o: &V, timestamp: u64) {
    if timestamp > num(o, "settled") + 900 {
        out["expired"] = json!(true);
    } else {
        out["confirmation"] = o["code"].clone();
    }
}
#[test]
fn rotates_words() {
    let mut e = json!({"words":["sun","moon"]});
    let mut o = json!({});
    for w in ["sun", "moon", "sun"] {
        paid(&mut e, &mut o).unwrap();
        assert_eq!(o["code"], w)
    }
}
// RFC 6238, 30 second steps and six digits. Only 160-bit Base32 keys.
fn otp_key(input: &str) -> Res<Vec<u8>> {
    if input.len() != 32 {
        return Err("Use a 32-character Base32 key");
    }
    let mut buf = 0u32;
    let mut bits = 0;
    let mut key = vec![];
    for c in input.to_ascii_uppercase().bytes() {
        let value = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"
            .iter()
            .position(|&x| x == c)
            .ok_or("Invalid Base32")?;
        buf = (buf << 5) | value as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            key.push((buf >> bits) as u8)
        }
    }
    Ok(key)
}
fn totp(input: &str, seconds: u64) -> Res<String> {
    use sha1_smol::Sha1;
    let mut key = otp_key(input)?;
    key.resize(64, 0);
    let mut inner = Sha1::from(key.iter().map(|x| x ^ 0x36).collect::<Vec<_>>());
    inner.update(&(seconds / 30).to_be_bytes());
    let mut outer = Sha1::from(key.iter().map(|x| x ^ 0x5c).collect::<Vec<_>>());
    outer.update(&inner.digest().bytes());
    let mac = outer.digest().bytes();
    let offset = (mac[19] & 15) as usize;
    let value = u32::from_be_bytes(mac[offset..offset + 4].try_into().unwrap()) & 0x7fffffff;
    Ok(format!("{:06}", value % 1000000))
}
#[test]
fn rfc6238_vector() {
    assert_eq!(
        totp("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", 59).unwrap(),
        "287082"
    );
}

fn show(v: V) -> Res {
    let e = active(field(&v, "id")?)?;
    let (items, total) = rows(
        E,
        json!({"parent":e["parent"],"active":true}),
        num(&v, "offset").min(1_000_000) as u32,
        PAGE,
    )?;
    let mut result = public(&e);
    result["items"] = json!(items.iter().map(public).collect::<Vec<_>>());
    result["itemsTotal"] = json!(total);
    Ok(result)
}
fn quote(v: V) -> Res {
    let e = active(field(&v, "id")?)?;
    let sats = price(&e)?;
    Ok(
        json!({"tag":"payRequest","callback":format!("{}/api/v1/ext/{APP}/callback/{}?request={}",text(&e,"origin"),text(&e,"id"),id()),
        "metadata":metadata(&e)?,"minSendable":sats*1000,"maxSendable":sats*1000}),
    )
}
fn accepts_amount(price: u64, requested: u64, fiat: bool) -> bool {
    requested > 0
        && if fiat {
            (price as u128 * 995..=price as u128 * 1010).contains(&(requested as u128 * 1000))
        } else {
            requested == price
        }
}
fn callback(v: V) -> Res {
    let amount = bounded(&v, "amount", 2_100_000_000_000_000_000)?;
    if !amount.is_multiple_of(1000) {
        return Err("Use whole satoshis");
    }
    checkout(&v, Some(amount / 1000))
}
fn submit(v: V) -> Res {
    checkout(&v, None)
}
fn lines(v: &V, root: &V, lnurl: bool) -> Res<Vec<(String, u64)>> {
    if lnurl || v["items"].is_null() {
        return Ok(vec![(field(root, "id")?.into(), 1)]);
    }
    let items = v["items"].as_array().ok_or("Invalid basket")?;
    if items.is_empty() || items.len() > 20 {
        return Err("Select 1–20 items");
    }
    let mut lines = vec![];
    for item in items {
        let product = field(item, "id")?;
        if lines.iter().any(|(key, _)| key == product) {
            return Err("Duplicate item");
        }
        lines.push((product.to_string(), bounded(item, "quantity", 99)?));
    }
    lines.sort();
    Ok(lines)
}
fn checkout(v: &V, lnurl_amount: Option<u64>) -> Res {
    let e = active(field(v, "id")?)?;
    let basket = lines(v, &e, lnurl_amount.is_some())?;
    let request = field(v, "request")?;
    if !(16..=64).contains(&request.len())
        || !request
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err("Missing checkout reference");
    }
    // All exports share the owner lock. Persist the request before calling the
    // invoice host so duplicate callbacks cannot issue a second invoice.
    if let Some(o) = rows(O, json!({"request":request}), 0, 1)?.0.pop() {
        if o["entry"] != e["id"]
            || o["basket"] != json!(basket)
            || o["lnurl"] != json!(lnurl_amount)
            || (!v["sats"].is_null() && num(v, "sats") != num(&o, "amount"))
        {
            return Err("Checkout reference already in use");
        }
        if lnurl_amount.is_none() && v["recoverOnly"] == true {
            return Ok(json!({"id":o["id"],"status":o["status"]}));
        }
        if lnurl_amount.is_some() && o["status"] == "paid" {
            return Err("Invoice already paid");
        }
        return invoice_response(&o);
    }
    if lnurl_amount.is_none() && v["recoverOnly"] == true {
        return Ok(json!({"status":"absent"}));
    }
    let mut amount = 0u64;
    let mut items = vec![];
    for (product, quantity) in &basket {
        let item = if product == text(&e, "id") {
            e.clone()
        } else {
            active(product)?
        };
        if item["parent"] != e["parent"] || item["wallet"] != e["wallet"] {
            return Err("Items must belong to one shop");
        }
        let unit = price(&item)?;
        amount = amount.checked_add(unit * quantity).ok_or("Invalid total")?;
        items.push(json!({"title":item["title"],"quantity":quantity,"price":item["amount"],"currency":item["currency"],"unitSats":unit}));
    }
    if let Some(n) = lnurl_amount {
        if !accepts_amount(amount, n, !matches!(text(&e, "currency"), "SAT" | "SATS")) {
            return Err("Price changed. Scan again");
        }
        amount = n;
    }
    if amount > 2_100_000_000_000_000 || (!v["sats"].is_null() && num(v, "sats") != amount) {
        return Err("Incorrect amount");
    }
    let source = id();
    let mut o = json!({"id":source,"parent":e["parent"],"entry":e["id"],"origin":e["origin"],"wallet":e["wallet"],
        "request":request,"amount":amount,"msat":amount*1000,"created":now(),"status":"issuing","basket":basket,"lnurl":lnurl_amount,"items":items});
    let meta = if lnurl_amount.is_some() {
        Some(metadata(&e)?.bytes().map(|b| format!("{b:02x}")).collect())
    } else {
        None
    };
    put(O, &o, None)?;
    let invoice = h::create_invoice_public(&h::InvoicePublicRequest {
        source_id: source,
        amount: amount as f64,
        currency: "sat".into(),
        memo: if lnurl_amount.is_some() {
            text(&e, "title").into()
        } else {
            "Offline Pay order".into()
        },
        extra: vec![],
        description_hash: None,
        unhashed_description: meta,
        expiry: Some(900),
    });
    if invoice.payment_hash.is_empty() || invoice.payment_request.is_empty() {
        return Err("Invoice binding unavailable");
    }
    o["hash"] = json!(invoice.payment_hash);
    o["pr"] = json!(invoice.payment_request);
    o["status"] = json!("pending");
    put(O, &o, None)?;
    invoice_response(&o)
}
fn invoice_response(o: &V) -> Res {
    match text(o, "status") {
        "issuing" => Err("Issuance interrupted. Contact the merchant with the checkout reference"),
        "failed" => Err("Invoice failed. Check the wallet before starting a new purchase"),
        "paid" => Ok(json!({"id":o["id"],"status":"paid","amount":o["amount"]})),
        _ => Ok(
            json!({"id":o["id"],"pr":field(o,"pr")?,"amount":o["amount"],"routes":[],"successAction":{"tag":"url","description":"View receipt","url":format!("{}/ext/{APP}/r/{}",text(o,"origin"),text(o,"id"))}}),
        ),
    }
}
fn matches(o: &V, event: &V) -> bool {
    event["status"] == "success"
        && event["pending"] == false
        && event["extension"] == APP
        && event["walletId"] == o["wallet"]
        && event["paymentHash"] == o["hash"]
        && event["amount"] == o["msat"]
        && event["extra"]["source_id"] == o["id"]
        && num(o, "msat") > 0
        && !text(o, "hash").is_empty()
}
#[test]
fn settlement_is_bound_to_the_invoice() {
    let o = json!({"wallet":"w","hash":"h","id":"a","msat":1000});
    let v = json!({"walletId":"w","paymentHash":"h","extension":APP,"status":"success","amount":1000,"pending":false,"extra":{"source_id":"a"}});
    assert!(matches(&o, &v));
    for k in [
        "walletId",
        "paymentHash",
        "extension",
        "status",
        "amount",
        "pending",
        "extra",
    ] {
        let mut bad = v.clone();
        bad[k] = V::Null;
        assert!(!matches(&o, &bad))
    }
}

fn bind(o: &mut V, hash: &str) -> Res<h::InvoiceStatusResponse> {
    if hash.len() != 64
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        || (o["status"] != "issuing" && o["hash"] != hash)
    {
        return Err("Invalid invoice reference");
    }
    let status = h::invoice_status(&h::InvoiceStatusRequest {
        payment_hash: hash.into(),
        source_id: field(o, "id")?.into(),
    });
    if i128::from(status.amount_msat) != i128::from(num(o, "msat")) {
        return Err("Payment amount mismatch");
    }
    if o["status"] == "issuing" {
        o["hash"] = json!(hash);
        o["status"] = json!("pending");
        put(O, o, None)?;
    }
    Ok(status)
}
fn reconcile(v: &V) -> Res {
    let mut o = get(O, field(v, "id")?, None)?;
    if o["status"] == "paid" {
        return Ok(json!({"status":"paid"}));
    }
    let hash = if o["status"] == "issuing" {
        field(v, "hash")?
    } else {
        field(&o, "hash")?
    }
    .to_string();
    bind(&mut o, &hash)?;
    let result = h::refresh_payment(&h::RefreshPaymentRequest {
        wallet_id: field(&o, "wallet")?.into(),
        checking_id: hash.clone(),
    });
    if result.payment_hash != hash || result.amount_msat != num(&o, "msat") {
        return Err("Payment mismatch");
    }
    refresh(&mut o)?;
    Ok(json!({"status":o["status"]}))
}
fn settle(event: V) -> Res {
    let key = field(&event["extra"], "source_id")?;
    let mut o = get(O, key, None)?;
    if o["status"] == "issuing" {
        bind(&mut o, field(&event, "paymentHash")?)?;
    }
    if !matches(&o, &event) {
        return Err("Unrelated payment");
    }
    fulfill(key)?;
    Ok(json!({"ok":true}))
}
fn fulfill(key: &str) -> Res {
    tx(|t| {
        let mut o = get(O, key, Some(t))?;
        if o["status"] == "paid" {
            return Ok(o);
        }
        if !matches!(text(&o, "status"), "pending" | "failed") {
            return Err("Invoice is unbound");
        }
        let mut settings = get(SHOPS, field(&o, "parent")?, Some(t))?;
        if settings["wallet"] != o["wallet"] {
            return Err("Incorrect wallet");
        }
        o["status"] = json!("paid");
        o["settled"] = json!(now());
        paid(&mut settings, &mut o)?;
        put(SHOPS, &settings, Some(t))?;
        put(O, &o, Some(t))?;
        Ok(o)
    })
}
fn refresh(o: &mut V) -> Res<()> {
    let hash = field(o, "hash")?.to_owned();
    let status = bind(o, &hash)?;
    if status.paid && !status.failed && !status.pending {
        *o = fulfill(field(o, "id")?)?;
    } else if status.failed && !status.pending && !status.paid && o["status"] != "failed" {
        o["status"] = json!("failed");
        put(O, o, None)?;
    }
    Ok(())
}
fn receipt(v: V) -> Res {
    let mut o = get(O, field(&v, "id")?, None)?;
    if matches!(text(&o, "status"), "pending" | "failed") {
        refresh(&mut o)?
    }
    let mut out = json!({"status":o["status"],"items":o["items"],"amount":o["amount"],"settled":o["settled"]});
    if o["status"] == "pending" {
        out["pr"] = o["pr"].clone()
    }
    if o["status"] == "paid" {
        deliver(&mut out, &o, now())
    }
    Ok(out)
}
#[test]
fn shared_wordlist_supports_phrases_and_reset() {
    let mut s = json!({});
    configure(&mut s, &json!({"words":"macaroni penguin\ncat"})).unwrap();
    let mut o = json!({});
    paid(&mut s, &mut o).unwrap();
    assert_eq!(o["code"], "macaroni penguin");
    configure(&mut s, &json!({"method":"none"})).unwrap();
    let mut next = json!({});
    paid(&mut s, &mut next).unwrap();
    assert!(next["code"].is_null());
    assert!(configure(&mut s, &json!({"method":"totp","otp":"short"})).is_err());
}
#[test]
fn basket_rejects_duplicate_and_invalid_quantities() {
    for items in [
        json!([]),
        json!([{"id":"a","quantity":0}]),
        json!([{"id":"a","quantity":100}]),
        json!([{"id":"a","quantity":1},{"id":"a","quantity":1}]),
    ] {
        assert!(lines(&json!({"items":items}), &V::Null, false).is_err());
    }
    let v = json!({"items":[{"id":"b","quantity":2},{"id":"a","quantity":3}]});
    assert_eq!(
        lines(&v, &V::Null, false).unwrap(),
        vec![("a".into(), 3), ("b".into(), 2)]
    );
    assert_eq!(
        lines(&v, &json!({"id":"item"}), true).unwrap(),
        vec![("item".into(), 1)]
    );
}
#[test]
fn fiat_slippage_does_not_apply_to_sats() {
    assert!(accepts_amount(1000, 995, true));
    assert!(accepts_amount(1000, 1010, true));
    assert!(!accepts_amount(1000, 994, true));
    assert!(!accepts_amount(1000, 1011, true));
    assert!(!accepts_amount(1000, 999, false));
}
#[test]
fn safe_lnurl_metadata() {
    let v = json!({"description":"A product","image":"data:image/png;base64,ABCD"});
    assert_eq!(
        metadata(&v).unwrap(),
        r#"[["text/plain","A product"],["image/png;base64","ABCD"]]"#
    );
    assert!(!valid_image("data:image/svg+xml;base64,ABCD"));
    assert!(!valid_image("javascript:alert(0)"));
}

#[test]
fn elapsed_receipts_cannot_refresh_confirmation_codes() {
    let o = json!({"settled":1,"code":"blue"});
    let mut out = json!({});
    deliver(&mut out, &o, 902);
    assert_eq!(out, json!({"expired":true}));
}
