# Offline Pay

Rust WASM migration of [LNbits Offline Shop](https://github.com/lnbits/offlineshop/tree/30c26c8). Use an isolated LNbits instance and FakeWallet during review. Existing Python databases are outside this migration.

## Using the shop

Each Lightning receiving wallet has one catalog and one confirmation sequence.

1. Select the wallet and choose **Add new item**. Set a name, description and price in whole sats or a supported fiat currency. Uploaded JPEG and PNG thumbnails are resized for the LNURL metadata budget. HTTPS images open through the parent link prompt.
2. **Print QR codes** generates a sheet of enabled items on the current page. Approve printing in LNbits. The merchant can display the sheet without an online terminal. The customer needs connectivity and an LNURL-pay wallet. Each QR requests payment for one item.
3. **Open shop** shares the basket page. Buyers may combine up to 20 products from the same wallet, with up to 99 units per product. The server computes the total and the buyer reviews the final sat amount before paying.
4. Choose a confirmation method. Wordlist cycles through the shop's sequence, including multiple-word lines. Updating the list resets the counter. TOTP generates a dedicated setup QR for a test authenticator and uses six digits at 30-second intervals. **Nothing** disables codes.

The confirmation code is assigned once per settled payment. Keep the receipt link private. The public receipt stops displaying the code after 15 minutes. A predictable word sequence or a shared time code alone cannot prove payment. Check the order details, amount and time against the wallet. The authenticator key lives in owner-scoped extension storage without extra encryption. Never reuse an existing key.

## Recovery

The browser stores a private checkout reference using the LNbits storage bridge. Save the private receipt link separately if storage is unavailable. Reopening the same shop page restores the checkout. The server verifies payment against its immutable invoice binding and advances the shop counter in the same transaction as the paid receipt.

- **Pending** means payment has yet to be verified. Use **Check payment** or have the owner select **Reconcile** in Sales.
- **Issuing** means the invoice creation response was interrupted. Compare the checkout reference and enter the payment hash from the receiving wallet. The host verifies the source, wallet and amount. An unrelated payment cannot fulfill the order.
- **Failed** records a confirmed failure. Verify the wallet before starting another purchase. An unresolved issuance with no matching invoice stays recorded for manual investigation. No automatic replacement invoice is generated.

## Build and verification

Use Rust 1.96.1, Node.js 24, Python 3.12 and a separate checkout of [LNbits dev at 19b80723](https://github.com/lnbits/lnbits/commit/19b80723d1bc3a4207b03efc76819c7825fedb83).

    export LNBITS_CORE_PATH=/absolute/path/to/lnbits
    (cd "$LNBITS_CORE_PATH" && uv sync --locked && npm ci --ignore-scripts && npx playwright install chromium)
    rustup target add wasm32-wasip2
    make check
    make test-integration PYTHON="$LNBITS_CORE_PATH/.venv/bin/python"
    (cd dist && shasum -a 256 -c SHA256SUMS)

The verify job runs formatting, native and WASM Clippy, Rust tests, the source build, installer and activation checks, FakeWallet payments, duplicate request and recovery tests and Chromium checks in the actual LNbits wrapper at desktop and mobile widths. Set SCREENSHOTS=1 locally for screenshots. Exchange rates are simulated. No live wallet, hardware authenticator or physical printer is needed. The installer ZIP is in dist.

The original Offline Shop icon and license are preserved. The host harness and bridge adapt code from LNbits offlinepos and twentyone. See LICENSE, LICENSE.offlinepos and LICENSE.twentyone.
