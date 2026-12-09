#!/bin/sh
# Create a small demo repository with history, branches, tags, a remote and
# local changes, for screenshots and manual testing.
#
#   scripts/demo-repo.sh DIR            # creates DIR/trail-notes and DIR/remote.git
#   scripts/demo-repo.sh DIR conflict   # ... then stops in a merge with one conflict
set -e
[ -n "$1" ] || { echo "usage: scripts/demo-repo.sh DIR [conflict]" >&2; exit 1; }
BASE=$(cd "$1" 2>/dev/null && pwd || (mkdir -p "$1" && cd "$1" && pwd))
REPO="$BASE/trail-notes"
REMOTE="$BASE/remote.git"
rm -rf "$REPO" "$REMOTE"
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
git init -q -b main "$REPO"
cd "$REPO"
git config user.name "Ada Park"
git config user.email "ada@example.com"
git config commit.gpgsign false
git config tag.gpgsign false

n=0
commit() { # author email message
  n=$((n + 1))
  stamp="2026-11-$(printf %02d $((n + 2)))T1$((n % 10)):24:00+01:00"
  git add -A
  GIT_AUTHOR_NAME="$1" GIT_AUTHOR_EMAIL="$2" GIT_AUTHOR_DATE="$stamp" GIT_COMMITTER_DATE="$stamp" \
    git commit -q -m "$3"
}

mkdir -p src docs
cat > README.md <<'EOF'
# Trail Notes

Keep notes about hiking trails: distance, elevation and conditions.

## Usage

    npm install
    npm run notes -- list
EOF
cat > src/format.ts <<'EOF'
export interface Trail {
  id: number;
  name: string;
  distanceKm: number;
  elevationM: number;
}

export function formatId(id: number): string {
  return `T-${id.toString().padStart(4, "0")}`;
}

export function formatDistance(km: number): string {
  return `${km.toFixed(1)} km`;
}

export function formatTrail(trail: Trail): string {
  const id = formatId(trail.id);
  return `${id} ${trail.name} (${formatDistance(trail.distanceKm)})`;
}
EOF
cat > package.json <<'EOF'
{
  "name": "trail-notes",
  "version": "0.1.0",
  "private": true,
  "scripts": { "notes": "tsx src/cli.ts" }
}
EOF
commit "Ada Park" ada@example.com "Initial commit"
cat > src/cli.ts <<'EOF'
import { formatTrail, Trail } from "./format";

const trails: Trail[] = [
  { id: 1, name: "Lakeside Loop", distanceKm: 6.4, elevationM: 120 },
  { id: 2, name: "Ridge Path", distanceKm: 11.2, elevationM: 840 },
];

for (const trail of trails) {
  console.log(formatTrail(trail));
}
EOF
commit "Ada Park" ada@example.com "Add a command line to list trails"
GIT_COMMITTER_DATE="$stamp" git tag -a v0.1.0 -m "First release"
printf '\n## Data\n\nTrails live in `data/trails.json`.\n' >> README.md
commit "Ben Ortiz" ben@example.com "Document where trail data lives"
cat > docs/conditions.md <<'EOF'
# Trail conditions

Record snow, mud and closures with the date you saw them.
EOF
commit "Chloé Martin" chloe@example.com "Add a guide for recording conditions"

git switch -q -c feature/elevation
sed -i.bak 's/return `${id} ${trail.name} (${formatDistance(trail.distanceKm)})`;/return `${id} ${trail.name} (${formatDistance(trail.distanceKm)}, ↑${trail.elevationM} m)`;/' src/format.ts && rm src/format.ts.bak
commit "Ben Ortiz" ben@example.com "Show elevation gain next to the distance"
git switch -q main
n=$((n + 1))
GIT_AUTHOR_DATE="2026-11-$(printf %02d $((n + 2)))T15:10:00+01:00" GIT_COMMITTER_DATE="2026-11-$(printf %02d $((n + 2)))T15:10:00+01:00" \
  git merge -q --no-ff --no-edit feature/elevation
sed -i.bak 's/"version": "0.1.0"/"version": "0.2.0"/' package.json && rm package.json.bak
commit "Ada Park" ada@example.com "Release 0.2.0"
GIT_COMMITTER_DATE="$stamp" git tag -a v0.2.0 -m "Elevation in listings"

git switch -q -c feature/search
cat > src/search.ts <<'EOF'
import { Trail } from "./format";

export function search(trails: Trail[], query: string): Trail[] {
  const q = query.trim().toLowerCase();
  return trails.filter((t) => t.name.toLowerCase().includes(q));
}
EOF
commit "Chloé Martin" chloe@example.com "Search trails by name"
git switch -q main

git init -q --bare "$REMOTE"
git remote add origin "$REMOTE"
git push -q -u origin main feature/search 2>/dev/null
printf '\nSee `docs/conditions.md` for reporting conditions.\n' >> README.md
commit "Ada Park" ada@example.com "Link the conditions guide from the README"

# Local work in progress: one staged and two unstaged changes.
cat > src/format.ts <<'EOF'
export interface Trail {
  id: number;
  name: string;
  distanceKm: number;
  elevationM: number;
  difficulty?: "easy" | "moderate" | "hard";
}

export function formatId(id: number): string {
  return `T-${String(id).padStart(4, "0")}`;
}

export function formatDistance(km: number, unit: "km" | "mi" = "km"): string {
  const value = unit === "mi" ? km * 0.621371 : km;
  return `${value.toFixed(1)} ${unit}`;
}

export function formatTrail(trail: Trail): string {
  const id = formatId(trail.id);
  const level = trail.difficulty ? ` · ${trail.difficulty}` : "";
  return `${id} ${trail.name} (${formatDistance(trail.distanceKm)}, ↑${trail.elevationM} m)${level}`;
}
EOF
sed -i.bak 's/Record snow, mud and closures/Record snow, ice, mud and closures/' docs/conditions.md && rm docs/conditions.md.bak
git add docs/conditions.md
cat > src/units.ts <<'EOF'
export const KM_PER_MILE = 1.609344;
EOF
if [ "${2:-}" = conflict ]; then
  # Two branches change the same line of the ID format.
  git reset -q --hard && rm -f src/units.ts
  git switch -q -c fix/id-format
  sed -i.bak 's/padStart(4, "0")/padStart(6, "0")/' src/format.ts && rm src/format.ts.bak
  commit "Ben Ortiz" ben@example.com "Pad trail IDs to six digits"
  git switch -q main
  sed -i.bak 's/`T-${id.toString().padStart(4, "0")}`/`TR-${id.toString().padStart(5, "0")}`/' src/format.ts && rm src/format.ts.bak
  commit "Ada Park" ada@example.com "Use the TR prefix for trail IDs"
  git merge -q fix/id-format >/dev/null 2>&1 || true
fi
echo "$REPO"
