"""Emit crates/ratchet-store/src/migrations_generated.rs from the reference db.py."""

import sys

from relay.storage import db

commit = sys.argv[1]
out = [
    "//! Schema migration statements v1..v{} copied from the reference".format(db.SCHEMA_VERSION),
    "//! implementation (`relay/storage/db.py` at {}).".format(commit),
    "//!",
    "//! GENERATED — do not edit by hand. The statements must stay byte-identical",
    "//! to the reference so `sqlite_master` converges to the same schema",
    "//! (SPEC App. E.5). Finalizers (v8) are ported by hand in `migrations.rs`.",
    "",
    "pub const SCHEMA_VERSION: i64 = {};".format(db.SCHEMA_VERSION),
    "",
    "/// `MIGRATIONS[n - 1]` holds the statements that take a ledger from v(n-1) to vn.",
    "pub const MIGRATIONS: [&[&str]; {}] = [".format(db.SCHEMA_VERSION),
]
for version in range(1, db.SCHEMA_VERSION + 1):
    out.append("    // v{}".format(version))
    out.append("    &[")
    for statement in db._MIGRATIONS[version]:
        assert '"#' not in statement
        out.append('        r#"{}"#,'.format(statement))
    out.append("    ],")
out.append("];")
out.append("")
out.append("/// Versions whose statements are followed by a hand-ported finalizer.")
out.append("pub const FINALIZED_VERSIONS: &[i64] = &[{}];".format(
    ", ".join(str(v) for v in sorted(db._MIGRATION_FINALIZERS))
))
sys.stdout.write("\n".join(out) + "\n")
