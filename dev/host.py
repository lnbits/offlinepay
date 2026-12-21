"""Exercise the actual LNbits extension manager in a disposable FakeWallet server."""

import asyncio
import hashlib
import json
import os
from pathlib import Path
import secrets
import socket
import sys
import tempfile
from zipfile import ZipFile
from unittest.mock import patch
import httpx
import uvicorn

ROOT = Path(__file__).resolve().parents[1]
CORE = Path(os.environ["LNBITS_CORE_PATH"]).resolve()
CONFIG = json.loads((ROOT / "config.json").read_text())
EXT, VERSION = (CONFIG["id"], CONFIG["version"])
ZIP = ROOT / "dist" / f"{EXT}-{VERSION}.zip"
REGISTRY = "https://raw.githubusercontent.com/lnbits/lnbits-extensions-wasm/main/extensions-dev.json"
PUBLISHED = False
SOURCE = REGISTRY if PUBLISHED else "https://fixtures.invalid/extensions-dev.json"
ORIGINAL = None
ORIGINAL_MANIFEST = "https://fixtures.invalid/python.json"


def local_artifacts():
    """Only substitute external fixture bytes. The installer checks the digest."""
    from lnbits.core.models import extensions
    from wasmtime import Engine
    from wasmtime.component import Component

    with ZipFile(ZIP) as archive:
        engine = Engine()
        module = Component(engine, archive.read(f"{EXT}/" + CONFIG["wasm"]["module"]))
        exports = module.type.exports(engine)
        for export in CONFIG["wasm"]["exports"]:
            assert export["name"] in exports, export
    archive_url = f"https://fixtures.invalid/{ZIP.name}"
    details_url = "https://fixtures.invalid/config.json"
    release = dict(
        CONFIG,
        archive=archive_url,
        details_link=details_url,
        hash=hashlib.sha256(ZIP.read_bytes()).hexdigest(),
        repo=f"https://github.com/lnbits/{EXT}",
    )
    metadata = {SOURCE: {"extensions": [release]}, details_url: CONFIG}
    archives = {archive_url: ZIP}

    async def fetch(url, error_msg):
        return metadata[url]

    async def download(url, save_path):
        save_path.write_bytes(archives[url].read_bytes())

    extensions.extension_metadata_get = fetch
    extensions.download_url_async = download


async def run_tests(base):
    manager = "/api/v1/extension"
    endpoint = f"{manager}/{EXT}"
    async with httpx.AsyncClient(base_url=base, timeout=90, trust_env=False) as api:
        password = secrets.token_hex(18)
        login = await api.put(
            "/api/v1/auth/first_install",
            json={
                "username": "extension_admin",
                "password": password,
                "password_repeat": password,
                "first_install_token": "",
            },
        )
        token = login.raise_for_status().json()["access_token"]
        api.headers["Authorization"] = f"Bearer {token}"
        releases = (await api.get(endpoint + "/releases")).raise_for_status().json()
        matches = [
            r
            for r in releases
            if r["version"] == VERSION and r["source_repo"] == SOURCE
        ]
        assert len(matches) == 1, releases
        release = matches[0]
        assert release["hash"] == hashlib.sha256(ZIP.read_bytes()).hexdigest()
        assert {p["id"] for p in release["permissions"]} == {
            p["id"] for p in CONFIG["permissions"]
        }
        response = await api.post(
            manager,
            json={
                "ext_id": EXT,
                "archive": release["archive"],
                "source_repo": SOURCE,
                "version": VERSION,
                "permissions": release["permissions"],
            },
        )
        if response.is_error:
            raise RuntimeError(
                f"Install failed ({response.status_code}) {response.text[:400]}"
            )
        for action in ("deactivate", "activate", "enable"):
            result = await api.put(f"{endpoint}/{action}")
            assert result.raise_for_status().json()["success"], action
        print("Verified installation, permissions and reactivation", EXT, flush=True)
        url = "/api/v1/ext/" + EXT
        wallet = (
            (await api.post("/api/v1/wallet", json={"name": "Test"}))
            .raise_for_status()
            .json()
        )

        async def call(method, route, payload=None):
            result = await api.request(method, url + route, json=payload)
            if result.is_error:
                raise RuntimeError(
                    f"{EXT} {route}: {result.status_code} {result.text[:300]}"
                )
            return result.json()

        board = await call("GET", "/dashboard")
        assert "entries" in board, board
        data = dict(
            action="create",
            title="Fixture",
            wallet=wallet["id"],
            origin=base,
            description="Test",
            words="apple pear",
            amount=10,
            currency="sat",
        )
        entry = await call("POST", "/manage", data)
        assert entry["active"], entry
        path = "/view/" + entry["id"]
        shown = await call("GET", path)
        assert (
            "wallet" not in shown and "secret" not in shown and ("k1" not in shown)
        ), shown
        sale = await call(
            "POST",
            "/submit/" + entry["id"],
            dict(
                request="initial-checkout-1",
                rating=500,
                tag="sample",
                comment="Good",
                name="buyer",
                email="a@example.org",
                sats=10,
            ),
        )
        assert sale["pr"], sale
        status = await call("GET", "/receipt/" + sale["id"])
        assert status["status"] == "pending", status
        payer = (
            (await api.post("/api/v1/wallet", json={"name": "Payer"}))
            .raise_for_status()
            .json()
        )
        (
            await api.put(
                "/users/api/v1/balance", json={"id": payer["id"], "amount": 5000}
            )
        ).raise_for_status()
        async with httpx.AsyncClient(
            base_url=base,
            headers={"X-Api-Key": payer["adminkey"]},
            trust_env=False,
            timeout=30,
        ) as buyer:
            (
                await buyer.post(
                    "/api/v1/payments", json={"out": True, "bolt11": sale["pr"]}
                )
            ).raise_for_status()
        for attempt in range(25):
            status = await call("GET", "/receipt/" + sale["id"])
            if status["status"] == "paid":
                break
            await asyncio.sleep(0.1)
        assert status["status"] == "paid", status
        assert status == await call("GET", "/receipt/" + sale["id"])
        assert status["confirmation"] == "apple"
        print("Verified settlement and stable receipt", EXT, flush=True)
        shop = "/dashboard?wallet=" + wallet["id"]
        submit = "/submit/" + entry["id"]

        async def rejected(payload):
            response = await api.post(url + submit, json=payload)
            assert response.status_code == 400, response.text[:200]

        async def pay(sale):
            async with httpx.AsyncClient(
                base_url=base,
                headers={"X-Api-Key": payer["adminkey"]},
                trust_env=False,
                timeout=30,
            ) as buyer:
                (
                    await buyer.post(
                        "/api/v1/payments", json={"out": True, "bolt11": sale["pr"]}
                    )
                ).raise_for_status()
            receipt = await call("GET", "/receipt/" + sale["id"])
            assert receipt["status"] == "paid"
            return receipt

        assert "words" not in str(shown) and "otp" not in str(shown)
        assert not (
            await call("POST", submit, dict(request="initial-checkout-1", sats=10))
        ).get("pr")
        await rejected(dict(request="initial-checkout-1", sats=9))
        second = await call("POST", "/manage", dict(data, title="Second", amount=5))
        other = await call(
            "POST", "/manage", dict(data, title="Separate", wallet=payer["id"])
        )
        await rejected(
            dict(
                request="invalid-cross-shop", items=[{"id": other["id"], "quantity": 1}]
            )
        )
        await call("POST", "/manage", dict(action="toggle", id=second["id"]))
        await rejected(
            dict(
                request="disabled-product", items=[{"id": second["id"], "quantity": 1}]
            )
        )
        await call("POST", "/manage", dict(action="toggle", id=second["id"]))
        basket = dict(
            request="same-cart-attempt",
            items=[
                {"id": second["id"], "quantity": 2},
                {"id": entry["id"], "quantity": 3},
            ],
        )
        first, retry = await asyncio.gather(
            call("POST", submit, basket), call("POST", submit, basket)
        )
        assert first == retry and first["amount"] == 40
        await rejected(dict(basket, items=[{"id": second["id"], "quantity": 1}]))
        await call("POST", "/manage", dict(action="delete", id=second["id"]))
        receipt = await pay(first)
        assert receipt["confirmation"] == "pear" and len(receipt["items"]) == 2
        assert (await call("GET", shop))["shop"]["counter"] == 2
        print(
            "Verified multi-item checkout, disabled products, cross-shop rejection and replay",
            flush=True,
        )

        quote = await call("GET", "/lnurl/" + entry["id"])
        assert quote["minSendable"] == quote["maxSendable"] == 10000
        assert json.loads(quote["metadata"]) == [["text/plain", "Test"]]
        callback = quote["callback"]
        assert callback.startswith(base + url + "/callback/")
        assert (await api.get(callback + "&amount=9999")).json()["status"] == "ERROR"
        checkout = (await api.get(callback + "&amount=10000")).json()
        assert (
            checkout["pr"]
            and checkout == (await api.get(callback + "&amount=10000")).json()
        )
        assert (await pay(checkout))["confirmation"] == "apple"
        edited = await call(
            "POST",
            "/manage",
            dict(data, action="edit", id=entry["id"], amount=1.25, currency="USD"),
        )
        assert edited["currency"] == "USD"
        quote = await call("GET", "/lnurl/" + entry["id"])
        assert quote["minSendable"] == 1250000, quote
        await call("POST", "/manage", dict(data, action="edit", id=entry["id"]))
        settings = dict(action="settings", wallet=wallet["id"])
        secret = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"
        await call("POST", "/manage", dict(settings, method="totp", otp=secret))
        assert secret not in str(await call("GET", shop))
        assert secret not in str(await call("GET", path))
        otp = await pay(await call("POST", submit, dict(request="otp-test-reference")))
        assert len(otp["confirmation"]) == 6 and otp["confirmation"].isdigit()
        await call("POST", "/manage", dict(settings, method="none"))
        none = await pay(
            await call("POST", submit, dict(request="none-test-reference"))
        )
        assert none["confirmation"] is None
        print(
            "Verified LNURL callback, fractional fiat quote, TOTP and disabled confirmations",
            flush=True,
        )
        from lnbits.core.services.payments import create_payment_request
        from bech32 import bech32_encode, convertbits

        expected_lnurl = bech32_encode(
            "lnurl", convertbits((base + url + "/lnurl/" + entry["id"]).encode(), 8, 5)
        ).upper()
        lost = {}

        async def interrupted(*args, **kwargs):
            payment = await create_payment_request(*args, **kwargs)
            lost["pr"] = payment.bolt11
            lost["hash"] = payment.payment_hash
            raise ValueError("Simulated interruption after invoice creation")

        challenge = dict(request="interrupted-invoice")
        with patch("lnbits.core.services.payments.create_payment_request", interrupted):
            response = await api.post(url + submit, json=challenge)
            assert response.is_error
        recovered = await call("POST", submit, dict(challenge, recoverOnly=True))
        assert recovered["status"] == "issuing"
        await rejected(challenge)
        missing = await call(
            "POST", submit, dict(request="absent-reference", recoverOnly=True)
        )
        assert missing == {"status": "absent"}
        result = await call(
            "POST",
            "/manage",
            dict(action="reconcile", id=recovered["id"], hash=lost["hash"]),
        )
        assert result["status"] == "pending", result
        await pay(dict(lost, id=recovered["id"]))
        result = await call(
            "POST", "/manage", dict(action="reconcile", id=recovered["id"])
        )
        assert result["status"] == "paid"
        print(
            "Verified interrupted issuance, duplicate rejection and recovery",
            flush=True,
        )
        print("Verified owner and public routes", EXT, flush=True)
        browser = await asyncio.create_subprocess_exec(
            "node",
            "dev/browser.mjs",
            cwd=ROOT,
            env=dict(
                os.environ,
                BASE_URL=base,
                ADMIN_TOKEN=token,
                ENTRY_ID=entry["id"],
                WALLET_ID=wallet["id"],
                TEST_PAYER=payer["adminkey"],
                EXPECTED_LNURL=expected_lnurl,
            ),
        )
        if await browser.wait():
            raise RuntimeError("Browser verification failed")


async def test_server(data):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
        base = f"http://127.0.0.1:{port}"
        os.environ.update(
            HOST="127.0.0.1",
            PORT=str(port),
            LNBITS_BASEURL=base,
            LNBITS_BACKEND_WALLET_CLASS="FakeWallet",
            LNBITS_ADMIN_UI="true",
            LNBITS_ALLOW_NEW_ACCOUNTS="true",
            LNBITS_DATA_FOLDER=data,
            LNBITS_DATABASE_URL="",
            LNBITS_EXTENSIONS_PATH=data,
            LNBITS_WASM_EXTENSIONS_PATH=f"{data}/wasm_extensions",
            LNBITS_EXTENSIONS_MANIFESTS=json.dumps(
                [ORIGINAL_MANIFEST] if ORIGINAL else []
            ),
            LNBITS_EXTENSIONS_DEFAULT_INSTALL="[]",
            LNBITS_WASM_EXTENSIONS_MANIFESTS=json.dumps([SOURCE]),
            AUTH_HTTPS_ONLY="false",
            DEBUG="false",
            LNBITS_ENABLE_LOG_TO_FILE="false",
        )
        os.chdir(CORE)
        sys.path.insert(0, str(CORE))
        from lnbits.app import create_app
        from lnbits.settings import settings

        assert Path(settings.lnbits_path).resolve() == CORE / "lnbits"
        assert settings.lnbits_backend_wallet_class == "FakeWallet"
        if not PUBLISHED:
            local_artifacts()
        from lnbits.core import tasks
        from lnbits.utils import exchange_rates

        async def test_price(currency):
            return 100000.0

        async def test_rates(currency):
            return [("fixture", 100000.0)]

        tasks.btc_price_from_aggregator = exchange_rates.btc_price_from_aggregator = (
            test_price
        )
        tasks.btc_rates = exchange_rates.btc_rates = test_rates
        server = uvicorn.Server(uvicorn.Config(create_app(), log_level="warning"))
        serving = asyncio.create_task(server.serve(sockets=[sock]))
        try:
            async with asyncio.timeout(90):
                while not server.started:
                    if serving.done():
                        raise RuntimeError("Core failed to start")
                    await asyncio.sleep(0.05)
            await run_tests(base)
        finally:
            server.should_exit = True
            await asyncio.wait_for(serving, 15)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as data:
        asyncio.run(test_server(data))
