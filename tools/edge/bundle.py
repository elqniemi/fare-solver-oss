"""Sign and verify an offline M1 policy for one installed native engine build."""

import argparse
import hashlib
from importlib.util import find_spec
import json
from pathlib import Path

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey

import fare_solver as fs

DOMAIN = b"fare-solver-edge/v1\n"


def _manifest(policy: fs.Policy) -> bytes:
    module = find_spec("fare_solver._fare_solver")
    if module is None or module.origin is None:
        raise RuntimeError("native fare solver is unavailable")
    return json.dumps({
        "engine_version": fs.engine_version(),
        "native_sha256": hashlib.sha256(Path(module.origin).read_bytes()).hexdigest(),
        "compiled_ir_digest": policy.ir_digest,
        "tzdb_version": policy.tzdb_version,
        "price_epochs": [],
    }, sort_keys=True, separators=(",", ":")).encode()


def sign(source: str, key: Ed25519PrivateKey) -> bytes:
    """Compile authored JSON and bind its exact FSIR to the target engine and tzdb."""
    policy = fs.Policy.from_json(source)
    policy.prepare_requests()
    payload = DOMAIN + _manifest(policy) + b"\n" + policy.ir
    return key.sign(payload) + payload


def verify(bundle: bytes, trusted_key: Ed25519PublicKey) -> fs.Policy:
    """Only parse a bundle after authenticating the entire payload."""
    signature, payload = bundle[:64], bundle[64:]
    trusted_key.verify(signature, payload)
    if not payload.startswith(DOMAIN):
        raise ValueError("unsupported edge bundle format")
    manifest, _, ir = payload[len(DOMAIN):].partition(b"\n")
    policy = fs.Policy.from_ir(ir)
    if manifest != _manifest(policy):
        raise ValueError("bundle does not match the installed engine or policy")
    policy.prepare_requests()
    return policy


def verify_pem(bundle: bytes, public_key: bytes) -> fs.Policy:
    """Verify a snapshot of the deployment files against this process's engine."""
    key = serialization.load_pem_public_key(public_key)
    if not isinstance(key, Ed25519PublicKey):
        raise ValueError("an Ed25519 verification key is required")
    return verify(bundle, key)


def load(bundle: Path, public_key: Path) -> fs.Policy:
    return verify_pem(bundle.read_bytes(), public_key.read_bytes())


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("policy", type=Path)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--key", type=Path, required=True, help="private Ed25519 PEM on the signing host")
    args = parser.parse_args()
    key = serialization.load_pem_private_key(args.key.read_bytes(), password=None)
    if not isinstance(key, Ed25519PrivateKey):
        parser.error("an Ed25519 signing key is required")
    bundle = sign(args.policy.read_text(encoding="utf-8"), key)
    policy = verify(bundle, key.public_key())
    with args.bundle.open("xb") as output:
        output.write(bundle)
    print(policy.ir_digest)


if __name__ == "__main__":
    main()
