"""Build the self-contained, debug-signed AGF NativeActivity for USB qualification."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
ABI = "aarch64-linux-android"


def rust_environment():
    sdk = Path(os.environ["ANDROID_SDK_ROOT"]).resolve()
    ndk = Path(os.environ.get("ANDROID_NDK_HOME", sdk / "ndk/28.2.13676358")).resolve()
    prebuilt = next((ndk / "toolchains/llvm/prebuilt").glob("*/bin"))
    env = os.environ.copy()
    env.update(
        ANDROID_NDK_HOME=str(ndk),
        ANDROID_NDK_ROOT=str(ndk),
        CC_aarch64_linux_android=str(prebuilt / (ABI + "30-clang")),
        CXX_aarch64_linux_android=str(prebuilt / (ABI + "30-clang++")),
        AR_aarch64_linux_android=str(prebuilt / "llvm-ar"),
        CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=str(prebuilt / (ABI + "30-clang")),
    )
    target = Path(env.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    env["CARGO_TARGET_DIR"] = str(target)

    return env


def build(args):
    env = rust_environment()
    target = Path(env["CARGO_TARGET_DIR"])
    sdk = Path(env["ANDROID_SDK_ROOT"]).resolve()
    tools = sdk / "build-tools/35.0.0"
    java = Path(env["JAVA_HOME"]).resolve()
    env["PATH"] = str(java / "bin") + os.pathsep + env["PATH"]

    def run(argv):
        subprocess.run(list(map(str, argv)), env=env, cwd=ROOT, check=True)

    run(
        [
            "cargo",
            "build",
            "--locked",
            "--offline",
            "-j",
            "3",
            "--release",
            "--target",
            ABI,
            "-p",
            "agf-client",
            "--no-default-features",
            "--example",
            "agf_android",
        ]
    )
    library = target / ABI / "release/examples/libagf_android.so"
    project = args.project.resolve()
    config = json.loads(project.read_bytes())
    lock = json.loads((project.parent / "content.lock").read_bytes())
    sources = {
        "project.agf.json": project,
        "content.lock": project.parent / "content.lock",
        "initial-view.json": project.parent / "initial-view.json",
    }
    for item in lock["files"]:
        name = item["path"]
        path = (project.parent / name).resolve()
        if (
            not path.is_relative_to(project.parent)
            or hashlib.sha256(path.read_bytes()).hexdigest() != item["sha256"]
        ):
            raise ValueError("invalid locked file " + name)
        sources[name] = path
    apk = args.out.resolve()
    apk.parent.mkdir(parents=True, exist_ok=True)
    key = args.keystore.resolve()
    if not key.exists():
        key.parent.mkdir(parents=True, exist_ok=True)
        run(
            [
                java / "bin/keytool",
                "-genkeypair",
                "-noprompt",
                "-keystore",
                key,
                "-storetype",
                "PKCS12",
                "-storepass",
                "android",
                "-keypass",
                "android",
                "-alias",
                "agf-usb",
                "-keyalg",
                "RSA",
                "-keysize",
                "2048",
                "-validity",
                "3650",
                "-dname",
                "CN=AGF Local USB Test",
            ]
        )
    with tempfile.TemporaryDirectory(dir=apk.parent) as scratch:
        temp = Path(scratch)
        run(
            [
                tools / "aapt2",
                "link",
                "-I",
                sdk / "platforms/android-35/android.jar",
                "--manifest",
                ROOT / "android/AndroidManifest.xml",
                "-o",
                temp / "raw.apk",
            ]
        )
        with zipfile.ZipFile(
            temp / "raw.apk", "a", zipfile.ZIP_DEFLATED, compresslevel=5
        ) as z:
            index = {}
            for name, path in sorted(sources.items()):
                data = path.read_bytes()
                index[name] = hashlib.sha256(data).hexdigest()
                z.writestr("assets/content/" + name, data)
            for path in sorted((project.parent / "LICENSES").glob("*.txt")):
                z.write(path, "assets/licenses/" + path.name)
            z.write(
                ROOT / "assets/fonts/NOTICE", "assets/licenses/DroidSansFallback.txt"
            )
            z.writestr("assets/agf-files.json", json.dumps(index, ensure_ascii=False))
            z.write(library, "lib/arm64-v8a/libagf_android.so")
        run(
            [
                tools / "zipalign",
                "-P",
                "16",
                "-f",
                "4",
                temp / "raw.apk",
                temp / "aligned.apk",
            ]
        )
        run(
            [
                tools / "apksigner",
                "sign",
                "--ks",
                key,
                "--ks-key-alias",
                "agf-usb",
                "--ks-pass",
                "pass:android",
                "--out",
                temp / "signed.apk",
                temp / "aligned.apk",
            ]
        )
        run([tools / "apksigner", "verify", "--verbose", temp / "signed.apk"])
        os.replace(temp / "signed.apk", apk)
    print(
        json.dumps(
            {
                "apk": str(apk),
                "sha256": hashlib.sha256(apk.read_bytes()).hexdigest(),
                "project_id": config["project_id"],
                "content_hash": lock["content_hash"],
                "package": "org.rge.agf.usbtest",
            }
        )
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument(
        "--project", type=Path, default=ROOT / "examples/archive-room/project.agf.json"
    )
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--keystore", type=Path, required=True)
    build(p.parse_args())
