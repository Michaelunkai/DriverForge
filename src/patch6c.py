#!/usr/bin/env python3
"""Phase 6 fix-up: staging test miscounted the loopback payload (30 bytes,
not 31). Runs ON the PC, in the source dir. Reuses patch6.patch.
"""
import sys
sys.path.insert(0, '.')
from patch6 import patch

patch("staging.rs", [
    (r"""        assert_eq!(s.size_bytes as usize, 31);""",
     r"""        assert_eq!(s.size_bytes as usize, 30);""", 1),
])

print("PATCH6C APPLIED")
