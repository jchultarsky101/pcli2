"""Adapt cargo-dist's Homebrew installer before publishing it to the tap."""

import re
import sys
from pathlib import Path


def prepare(source: str) -> str:
    # Only discard the alias helpers while every platform's alias map is empty.
    header, marker, rest = source.partition("  BINARY_ALIASES = {\n")
    aliases, _, install = rest.partition("  def install\n")
    if not marker or not re.fullmatch(
        r'(?:    "[\w-]+": +\{\},?\n)+  \}(?:\.freeze)?', aliases.split("\n\n", 1)[0]
    ):
        raise ValueError("New aliases or changed cargo-dist format. Review the formula.")
    call = "    install_binary_aliases!\n\n"
    if install.count(call) != 1 or not install.endswith("  end\nend\n"):
        raise ValueError("Unexpected cargo-dist install method")
    return header + "  def install\n" + install.replace(call, "").removesuffix("end\n") + '''
  test do
    assert_equal "pcli2 #{version}", shell_output("#{bin}/pcli2 --version").strip
  end
end
'''


if __name__ == "__main__":
    path = Path(sys.argv[1])
    path.write_text(prepare(path.read_text()))
