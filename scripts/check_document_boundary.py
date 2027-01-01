from pathlib import Path
import subprocess


def main():
    root = Path(__file__).resolve().parents[1]
    result = subprocess.run(
        [
            "cargo", "tree", "--color", "never", "--locked", "-p", "asterune-studio-document",
            "--edges", "normal,build,dev", "--target", "all", "--prefix", "none",
        ],
        cwd=root, capture_output=True, text=True, check=True,
    )
    packages = {line.split()[0] for line in result.stdout.splitlines() if line.strip()}
    found = sorted(
        name for name in packages
        if name in {"asterune-engine", "winit", "wgpu"} or name.startswith("wgpu-")
    )
    if found:
        raise SystemExit("The document depends on rendering/windowing: " + ", ".join(found))
    print("Document production, build and test dependencies exclude engine, wgpu and winit.")


if __name__ == "__main__":
    main()
