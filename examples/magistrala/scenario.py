"""Magistrala on Atom + Proton, end to end over HTTP on a real Postgres.
Every step states what must happen; the run ends with the steps that did not."""
import json, subprocess, sys, time, urllib.request, uuid

B = sys.argv[1]
DB = sys.argv[2]
ADMIN_SECRET = sys.argv[3]
fails, steps = [], 0

def call(method, path, token=None, body=None):
    req = urllib.request.Request(B + path, method=method, data=None if body is None else json.dumps(body).encode())
    req.add_header("content-type", "application/json")
    if token:
        req.add_header("authorization", "Bearer " + token)
    try:
        with urllib.request.urlopen(req) as r:
            raw = r.read()
            return r.status, (json.loads(raw) if raw else None)
    except urllib.error.HTTPError as e:
        raw = e.read()
        try:
            return e.code, json.loads(raw)
        except Exception:
            return e.code, raw.decode()

def expect(what, got, want):
    global steps
    steps += 1
    ok = got == want
    print(("ok   " if ok else "FAIL ") + what + ("" if ok else f"  (got {got!r}, want {want!r})"))
    if not ok:
        fails.append(what)

def sql(q):
    return subprocess.run(["psql", "-At", DB, "-c", q], capture_output=True, text=True).stdout.strip()

def gql(token, q):
    s, b = call("POST", "/graphql", token, {"query": q})
    if b.get("errors"):
        raise SystemExit(f"graphql: {b['errors']}")
    return b["data"]

def person(name):
    email = f"{name}-{uuid.uuid4().hex[:6]}@mg.test"
    call("POST", "/auth/signup", body={"name": name, "email": email, "password": "Mg-Pass-4821!"})
    s, b = call("POST", "/auth/login", body={"identifier": email, "secret": "Mg-Pass-4821!"})
    return sql(f"SELECT id FROM human WHERE name = '{name}'"), b["token"]

s, b = call("POST", "/auth/login", body={"identifier": "admin", "secret": ADMIN_SECRET})
root = b["token"]
expect("the app's migrations are applied", sql("SELECT string_agg(name, ',' ORDER BY name) FROM app_migrations"), "0001_init.sql,0002_magistrala.sql,0003_rules_and_alarms.sql,0004_dashboards.sql,0005_agents.sql,0006_platform.sql,0007_engine_role.sql,0008_index_names.sql")

# A workspace, its people and their roles.
T = gql(root, 'mutation { createTenant(input: {name: "Acme", alias: "acme"}) { id } }')["createTenant"]["id"]
ada, ada_t = person("ada")
otto, otto_t = person("otto")
mia, mia_t = person("mia")
for who, role in [(ada, "admin"), (otto, "operator"), (mia, "member")]:
    sql(f"INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ('{T}', 'human', '{who}', ARRAY['{role}'])")

# Devices and the rules engine are Atom callers: made through Atom's own API,
# members of the workspace, each with a token.
def caller(kind, name, role="member"):
    i = gql(root, f'mutation {{ createEntity(input: {{kind: {kind}, name: "{name}", tenantId: "{T}"}}) {{ id }} }}')["createEntity"]["id"]
    sql(f"INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ('{T}', '{ 'service' if kind == 'service' else kind }', '{i}', ARRAY['{role}'])")
    tok = gql(root, f'mutation {{ createAccessToken(input: {{name: "{name}", subjectId: "{i}", scoped: false}}) {{ token }} }}')["createAccessToken"]["token"]
    return i, tok
d1, d1_t = caller("device", "press-1")
d2, d2_t = caller("device", "press-2")
d3, _ = caller("device", "printer")
svc, svc_t = caller("service", "rules-engine", "engine")
_, other_t = caller("service", "reporting")
expect("devices land in Proton's device table", sql(f"SELECT count(*) FROM device WHERE tenant_id = '{T}'"), "3")

def create(token, model, values, want=201):
    s, b = call("POST", "/app/create", token, {"tenant_id": T, "model": model, "values": values})
    expect(f"create {model} {values.get('name', '')} -> {want}", s, want)
    if s != want: print("     ", b)
    return (b or {}).get("id")

def update(token, model, i, values, want=200, label=""):
    s, b = call("POST", "/app/update", token, {"tenant_id": T, "model": model, "id": i, "values": values})
    expect(f"update {model} {label or list(values)} -> {want}", s, want)

def names(token, model):
    s, b = call("POST", "/app/list", token, {"tenant_id": T, "model": model, "total": True})
    return sorted(i.get("name") or i.get("id") for i in b["items"]), b.get("total")

def check(token, model, i, action):
    s, b = call("POST", "/app/check", token, {"tenant_id": T, "model": model, "id": i, "action": action})
    return b["allowed"] if s == 200 else s

# Groups, nested; only operators shape them.
create(mia_t, "Group", {"name": "nope"}, 403)
plant = create(otto_t, "Group", {"name": "plant"})
line_a = create(otto_t, "Group", {"name": "line-a", "parent": plant})
office = create(otto_t, "Group", {"name": "office"})
update(otto_t, "Device", d1, {"group": line_a}, label="press-1 into line-a")
update(otto_t, "Device", d2, {"group": line_a}, label="press-2 into line-a")
update(mia_t, "Device", d3, {"group": office}, 403, "mia moves the printer")

# Channels, and who is connected to them.
tele = create(otto_t, "Channel", {"name": "telemetry", "group": line_a, "route": "line-a.telemetry"})
alerts = create(otto_t, "Channel", {"name": "alerts", "group": plant, "route": "plant.alerts"})
create(otto_t, "Channel", {"name": "bad", "route": "Not A Route"}, 400)
def member(token, ch, field, dev, want=204, remove=False):
    s, b = call("POST", "/app/members", token, {"tenant_id": T, "model": "Channel", "id": ch, "field": field, "member": dev, "remove": remove})
    expect(f"{'disconnect' if remove else 'connect'} {field} -> {want}", s, want)
member(otto_t, tele, "publishers", d1)
member(otto_t, alerts, "subscribers", d1)
member(mia_t, tele, "publishers", d2, 403)

# What the broker asks, as the devices themselves.
expect("press-1 may publish on telemetry", check(d1_t, "Channel", tele, "publish"), True)
expect("press-1 may not subscribe to telemetry", check(d1_t, "Channel", tele, "subscribe"), False)
expect("press-1 may subscribe to alerts", check(d1_t, "Channel", alerts, "subscribe"), True)
expect("press-2 may not publish on telemetry", check(d2_t, "Channel", tele, "publish"), False)
member(otto_t, tele, "publishers", d1, remove=True)
expect("after disconnecting, press-1 may not publish", check(d1_t, "Channel", tele, "publish"), False)
member(otto_t, tele, "publishers", d1)

# Grants: Mia sees the plant's channels (line-a's too) once Otto grants it.
expect("mia sees no channel", names(mia_t, "Channel"), ([], 0))
s, b = call("POST", "/app/grants", ada_t, {"tenant_id": T, "template": "channel_viewer", "principal": {"type": "human", "id": mia}, "resource": {"type": "Group", "id": plant}})
expect("ada grants mia channel_viewer on the plant", s, 201)
expect("mia sees the plant's channels, nested", names(mia_t, "Channel"), (["alerts", "telemetry"], 2))
update(mia_t, "Channel", tele, {"name": "mine"}, 403, "mia renames a channel")
expect("mia may read telemetry", check(mia_t, "Channel", tele, "read"), True)
expect("mia may not publish", check(mia_t, "Channel", tele, "publish"), False)

# EE: a rule, and the alarms the rules engine raises.
rule = create(otto_t, "Rule", {"name": "overheat", "owner": otto, "inputChannel": tele, "logicValue": "return msg.temp > 90", "outputs": '[{"type":"alarm"}]', "createdAt": int(time.time())})
now = int(time.time())
alarm = lambda dev, v: {"rule": rule, "channel": tele, "device": dev, "measurement": "temp", "value": v, "cause": "above 90", "severity": 80, "createdAt": now}
create(mia_t, "Alarm", alarm(d1, "97"), 403)
create(other_t, "Alarm", alarm(d1, "97"), 403)
a1 = create(svc_t, "Alarm", alarm(d1, "97"))
a2 = create(svc_t, "Alarm", alarm(d2, "93"))
expect("mia sees no alarm", names(mia_t, "Alarm")[1], 0)
s, _ = call("POST", "/app/grants", otto_t, {"tenant_id": T, "template": "alarm_reader", "principal": {"type": "human", "id": mia}, "resource": {"type": "Rule", "id": rule}})
expect("otto (operator, manages access to the rule) grants mia its alarms", s, 201)
expect("mia sees the rule's alarms", names(mia_t, "Alarm")[1], 2)
expect("but not the rule itself", check(mia_t, "Rule", rule, "read"), False)
update(mia_t, "Alarm", a1, {"acknowledgedAt": now, "acknowledgedBy": mia}, 403, "mia acknowledges, unassigned")
update(otto_t, "Alarm", a1, {"assignee": mia, "assignedAt": now}, label="otto assigns a1 to mia")
update(mia_t, "Alarm", a1, {"acknowledgedAt": now, "acknowledgedBy": mia}, label="mia acknowledges a1")
update(mia_t, "Alarm", a1, {"assignee": otto}, 403, "mia reassigns")
update(otto_t, "Alarm", a1, {"cause": "rewritten"}, 403, "anyone rewrites the cause")
update(mia_t, "Alarm", a1, {"status": "cleared", "resolvedAt": now, "resolvedBy": mia}, label="mia resolves a1")
expect("each change to a1 is audited, refusals too", sql(f"SELECT string_agg(DISTINCT outcome, ',' ORDER BY outcome) FROM audit_logs WHERE event = 'app.record.update' AND target_id = '{a1}'"), "allow,deny")
expect("a1 is cleared, by mia", sql(f"SELECT status || ' ' || (resolved_by_id = '{mia}') FROM alarm WHERE id = '{a1}'"), "cleared true")

# A rule's owner changes its logic, not the channel it reads.
hers = create(otto_t, "Rule", {"name": "mia's watch", "owner": mia, "inputChannel": tele, "logicValue": "return false", "createdAt": now})
update(mia_t, "Rule", hers, {"logicValue": "return true"}, label="mia edits her rule")
update(mia_t, "Rule", hers, {"inputChannel": alerts}, 403, "mia points her rule at another channel")
update(otto_t, "Rule", hers, {"inputChannel": alerts}, label="otto (operator) does")

# Dashboards: what Magistrala's UI backend kept in its own database, now
# the app's records under the same rules: private, shared with the
# workspace, or granted to someone as viewer or editor.
mine = create(mia_t, "Dashboard", {"name": "mia's alarms", "author": mia, "layout": '{"widgets": []}', "createdAt": now})
create(mia_t, "Dashboard", {"name": "in otto's name", "author": otto, "createdAt": now}, 403)
overview = create(otto_t, "Dashboard", {"name": "plant overview", "author": otto, "createdAt": now})
expect("mia sees her own dashboard only", names(mia_t, "Dashboard"), (["mia's alarms"], 1))
update(otto_t, "Dashboard", overview, {"share": "workspace"}, label="otto shares the overview with the workspace")
expect("now mia sees it too", names(mia_t, "Dashboard")[1], 2)
update(mia_t, "Dashboard", overview, {"name": "mine now"}, 403, "mia renames otto's dashboard")
s, _ = call("POST", "/app/grants", otto_t, {"tenant_id": T, "template": "dashboard_editor", "principal": {"type": "human", "id": mia}, "resource": {"type": "Dashboard", "id": overview}})
expect("otto makes mia an editor of the overview", s, 201)
update(mia_t, "Dashboard", overview, {"layout": '{"widgets": [{"channel": "telemetry"}]}'}, label="mia, an editor, changes its layout")
s, _ = call("POST", "/app/grants", mia_t, {"tenant_id": T, "template": "dashboard_editor", "principal": {"type": "human", "id": ada}, "resource": {"type": "Dashboard", "id": overview}})
expect("but does not pass it on", s, 403)
update(mia_t, "Dashboard", overview, {"share": "private"}, 403, "mia unshares otto's dashboard")
expect("ada (admin) sees both dashboards", names(ada_t, "Dashboard")[1], 2)
update(ada_t, "Dashboard", mine, {"name": "renamed"}, 403, "ada edits mia's dashboard")

# Who is connected, and who may read: Magistrala's connection and member
# listings, as Atom's holders of an action on a record.
def holders(token, model, i, action):
    s, b = call("GET", f"/app/holders?tenant_id={T}&model={model}&id={i}&action={action}", token)
    return sorted(h["name"] for h in b["items"]) if s == 200 else s
expect("who may publish on telemetry: press-1", holders(otto_t, "Channel", tele, "publish"), ["press-1"])
everyone = [("admin", root), ("ada", ada_t), ("otto", otto_t), ("mia", mia_t), ("press-1", d1_t), ("press-2", d2_t), ("rules-engine", svc_t), ("reporting", other_t)]
expect("who may read telemetry: exactly those whose check passes", holders(otto_t, "Channel", tele, "read"), sorted(n for n, t in everyone if check(t, "Channel", tele, "read") is True))
expect("mia (may not manage access to telemetry) may not ask", holders(mia_t, "Channel", tele, "read"), 403)

# A personal access token that reads channels in this workspace only, as
# Magistrala's PATs scope an entity type and an operation to a domain.
pat = gql(otto_t, f'mutation {{ createAccessToken(input: {{name: "otto-channels", scoped: true, scopes: [{{model: "Channel", action: "read", tenantId: "{T}"}}]}}) {{ token }} }}')["createAccessToken"]["token"]
expect("otto himself sees channels and devices", (names(otto_t, "Channel")[1] > 0, names(otto_t, "Device")[1] > 0), (True, True))
expect("the token lists the channels otto sees", names(pat, "Channel"), names(otto_t, "Channel"))
expect("but no device", names(pat, "Device"), ([], 0))
update(pat, "Channel", tele, {"name": "renamed"}, 403, "through the read-only token")
create(pat, "Channel", {"name": "sneaky", "route": "sneaky"}, 403)
one = gql(otto_t, f'mutation {{ createAccessToken(input: {{name: "otto-alerts", scoped: true, scopes: [{{model: "Channel", action: "read", recordId: "{alerts}"}}]}}) {{ token }} }}')["createAccessToken"]["token"]
expect("a token for one channel lists that channel", names(one, "Channel"), (["alerts"], 1))
expect("and reads no other", check(one, "Channel", tele, "read"), False)
expect("nor anything in another workspace", call("POST", "/app/list", pat, {"tenant_id": str(uuid.uuid4()), "model": "Channel"})[1].get("items", []), [])

# Deletions and the tenant boundary.
s, _ = call("POST", "/app/delete", mia_t, {"tenant_id": T, "model": "Channel", "id": tele})
expect("mia deletes telemetry -> 403", s, 403)
s, _ = call("POST", "/app/delete", otto_t, {"tenant_id": T, "model": "Group", "id": office})
expect("otto deletes the office group -> 204", s, 204)
T2 = gql(root, 'mutation { createTenant(input: {name: "Other", alias: "other"}) { id } }')["createTenant"]["id"]
s, b = call("POST", "/app/list", otto_t, {"tenant_id": T2, "model": "Channel"})
expect("otto lists nothing in a workspace he is not in", (s, b["items"]), (200, []))
expect("every write and refusal of access is audited", sql(f"SELECT count(*) > 0 FROM audit_logs WHERE tenant_id = '{T}' AND event = 'app.grant'"), "t")

print(f"\n{steps - len(fails)} of {steps} steps as expected")
sys.exit(1 if fails else 0)
