"""Public interfaces, evaluator-only controls and seeded defects for the six tasks."""
from typing import NamedTuple


class Policy(NamedTuple):
    brief: str
    args: str
    result: str
    requires: str
    ensures: str
    example: str
    expected: str
    correct: tuple[str, str]
    mutant: tuple[str, str]


POLICIES = {
    "inventory": Policy(
        "Return the new item count. Reject the entire addition if it would exceed capacity.",
        "used: int, capacity: int, added: int", "int",
        "0 <= used && used <= capacity && 0 <= added", "used <= result && result <= capacity",
        "3, 12, 2", "5",
        ("if added <= capacity - used { used + added } else { used }",
         "if added <= capacity - used then used + added else used"),
        ("if added < capacity - used { used + added } else { used }",
         "if added < capacity - used then used + added else used")),
    "reward": Policy(
        "Credit points once per player and event. seen is scoped to the current player.",
        "balance: int, points: int, seen: bool", "int",
        "0 <= balance && 0 <= points && points <= 9007199254740991 - balance",
        "balance <= result", "100, 5, false", "105",
        ("if seen { balance } else { balance + points }",
         "if seen then balance else balance + points"),
        ("balance + points", "balance + points")),
    "revision": Policy(
        "Apply a snapshot only if its revision is strictly newer.",
        "current: int, incoming: int", "bool", "current >= 0 && incoming >= 0",
        "result || incoming <= current", "0, 3", "true",
        ("incoming > current", "incoming > current"),
        ("incoming >= current", "incoming >= current")),
    "purchase": Policy(
        "Debit only affordable, previously unseen purchases. Prior receipts belong to the buyer.",
        "balance: int, price: int, seen: bool", "int", "balance >= 0 && price >= 0",
        "0 <= result && result <= balance", "100, 5, false", "95",
        ("if seen || price > balance { balance } else { balance - price }",
         "if seen or price > balance then balance else balance - price"),
        ("if price > balance { balance } else { balance - price }",
         "if price > balance then balance else balance - price")),
    "correction": Policy(
        "Route the movement correction to the authenticated sender. claimed is a wire field.",
        "sender: int, claimed: int", "int", "sender > 0 && claimed > 0", "result > 0",
        "1, 1", "1", ("sender", "sender"), ("claimed", "claimed")),
    "listener": Policy(
        "On start, connect once unless already closed. Stop permanently closes the listener. "
        "Return 1 to connect, -1 to disconnect, 0 to leave it alone.",
        "attached: bool, closed: bool, stop: bool", "int", "", "-1 <= result && result <= 1",
        "false, false, false", "1",
        ("if attached && stop { -1 } else { if attached || closed || stop { 0 } else { 1 } }",
         "if attached and stop then -1 elseif attached or closed or stop then 0 else 1"),
        ("if stop { -1 } else { 1 }", "if stop then -1 else 1")),
}


def template(p, luau):
    if luau:
        return (f"--!strict\nlocal function decide({p.args}): {p.result}\n"
                "    return __BODY__\nend\nreturn {decide = decide}\n").replace(": int", ": number").replace(": bool", ": boolean")
    requires = f"    requires {p.requires}\n" if p.requires else ""
    return (f"pub fn decide({p.args}) -> {p.result}\n{requires}    ensures {p.ensures}\n"
            '{ __BODY__ }\ntest "public example" { assert decide(' + p.example + ') == ' + p.expected + ' }\n')
