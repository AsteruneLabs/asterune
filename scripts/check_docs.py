#!/usr/bin/env python3
from collections import Counter
from pathlib import Path
import re
import subprocess
from urllib.parse import unquote, urlsplit


ROOT = Path(__file__).resolve().parents[1]


def prose(source: str) -> str:
    """Blank fenced code while preserving line numbers for diagnostics."""
    fence = None
    lines = []
    for line in source.splitlines(keepends=True):
        marker = re.match(r"^ {0,3}(`{3,}|~{3,})(.*)$", line)
        if marker:
            run, tail = marker.groups()
            if fence is None:
                fence = run
            elif run[0] == fence[0] and len(run) >= len(fence) and not tail.strip():
                fence = None
            lines.append("\n")
        else:
            lines.append("\n" if fence else line)
    return "".join(lines)


def headings(source: str) -> set[str]:
    seen = Counter()
    anchors = set(re.findall(r'<(?:a|[hH][1-6])\b[^>]*\b(?:id|name)="([^"]+)"', source))
    for title in re.findall(r"^ {0,3}#{1,6}\s+(.+?)\s*#*\s*$", source, re.MULTILINE):
        title = re.sub(r"\[([^]]+)\]\([^)]+\)", r"\1", title)
        title = re.sub(r"<[^>]+>", "", title).lower()
        slug = re.sub(r"[^\w\- ]", "", title).replace(" ", "-")
        anchors.add(f"{slug}-{seen[slug]}" if seen[slug] else slug)
        seen[slug] += 1
    return anchors


def check(root: Path) -> tuple[list[str], int, int]:
    listed = subprocess.check_output(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"],
        cwd=root,
    )
    files = {Path(name.decode()) for name in listed.split(b"\0") if name}
    documents = {
        path: prose((root / path).read_text(encoding="utf-8"))
        for path in files
        if path.suffix == ".md" and (root / path).is_file()
    }
    anchors = {path: headings(source) for path, source in documents.items()}
    directories = {parent for path in files for parent in path.parents}
    errors = []
    count = 0
    links = re.compile(r"\]\(\s*(<[^>]+>|[^\s)]+)|^ {0,3}\[[^]\n]+\]:\s*(<[^>]+>|\S+)", re.MULTILINE)
    for path, source in sorted(documents.items()):
        for match in links.finditer(source):
            destination = next(group for group in match.groups() if group).strip("<>")
            url = urlsplit(destination)
            if url.scheme or url.netloc:
                continue
            count += 1
            resolved = (root / path.parent / unquote(url.path)).resolve() if url.path else root / path
            line = source.count("\n", 0, match.start()) + 1
            location = f"{path}:{line}: {destination}"
            if not resolved.is_relative_to(root):
                errors.append(f"{location} — outside the checkout")
                continue
            target = resolved.relative_to(root)
            if (target not in files and target not in directories) or not resolved.exists():
                errors.append(f"{location} — missing or not versioned")
            elif url.fragment and target in anchors and unquote(url.fragment) not in anchors[target]:
                errors.append(f"{location} — heading not found")
    return errors, len(documents), count


if __name__ == "__main__":
    errors, documents, links = check(ROOT)
    if errors:
        raise SystemExit("\n".join(errors))
    print(f"Documentation links pass: {documents} Markdown files, {links} local links.")
