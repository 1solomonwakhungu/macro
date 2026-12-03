#!/usr/bin/env python3
"""Seed a local stack with a user and team that can create computers.

Idempotent; creates the owner's user rows, the team, and its owner membership
directly in Postgres without calling Stripe.

    seed.py --stack <instance> [--state <file.json>]

Prints the owner's ids for generate_local_e2e_token.
"""

import argparse
import json
import pathlib
import subprocess

EMAIL = "computer-bench@example.com"
USER_UUID = "019a6000-be4c-7000-8000-000000000002"
TEAM = "019a6000-be4c-7000-8000-000000000001"
LOCAL_CUSTOMER_ID = f"local_bench_{USER_UUID}"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--stack", required=True)
    parser.add_argument("--state", required=False)
    args = parser.parse_args()

    user = f"macro|{EMAIL}"
    if args.state:
        state_path = pathlib.Path(args.state)
        state = {"email": EMAIL, "macro_user_id": user, "team": TEAM}
        state_path.write_text(json.dumps(state))
        state_path.chmod(0o600)

    sql = f"""
INSERT INTO macro_user (id, username, email, stripe_customer_id)
  VALUES ('{USER_UUID}', '{EMAIL}', '{EMAIL}', '{LOCAL_CUSTOMER_ID}') ON CONFLICT (id) DO NOTHING;
INSERT INTO "User" (id, email, macro_user_id, "stripeCustomerId")
  VALUES ('{user}', '{EMAIL}', '{USER_UUID}', '{LOCAL_CUSTOMER_ID}') ON CONFLICT (id) DO NOTHING;
INSERT INTO team (id, name, owner_id, seat_count, paying)
  VALUES ('{TEAM}', 'Computer bench', '{user}', 1, true)
  ON CONFLICT (id) DO NOTHING;
INSERT INTO team_user (user_id, team_id, team_role) VALUES ('{user}', '{TEAM}', 'owner') ON CONFLICT DO NOTHING;
"""
    subprocess.run(
        [
            "docker",
            "exec",
            "-i",
            f"macro-{args.stack}-postgres-1",
            "psql",
            "-v",
            "ON_ERROR_STOP=1",
            "-U",
            "user",
            "-d",
            "macrodb",
        ],
        input=sql,
        text=True,
        check=True,
        capture_output=True,
    )
    print(json.dumps({"email": EMAIL, "macro_user_id": user, "team": TEAM}))


if __name__ == "__main__":
    main()
