
// ID is the id of a record.
type ID string

// Created names the record that an earlier write of the same group makes, by
// its place: Created(0) is that of the first.
func Created(write int) ID { return ID(created + strconv.Itoa(write)) }

const created = "created:"

func (id ID) MarshalJSON() ([]byte, error) {
	if n, ok := strings.CutPrefix(string(id), created); ok {
		if write, err := strconv.Atoi(n); err == nil {
			return json.Marshal(map[string]int{"created": write})
		}
	}
	return json.Marshal(string(id))
}

// Config says how to reach Atom, and as whom.
type Config struct {
	// Where Atom answers: http://localhost:8080
	URL string
	// Whose rules decide: a person's token, or the service's own.
	Token string
	// The tenant to work in. Needed by callers who belong to several.
	Tenant ID
	// One that waits half a minute at most, without it.
	HTTP *http.Client
	// How often to send again what got no answer: twice without it, -1 for never.
	Retries int
}

// Error is Atom saying no, or nothing.
type Error struct {
	// The HTTP status. 0 when Atom did not answer: that is not a no.
	Status  int
	Code    string
	Message string
	// Someone changed the record since you read it, and it is at this revision
	// now. Read it again.
	Revision *int64
	// When to ask again, if Atom said.
	RetryAfter time.Duration
	cause      error
}

func (e *Error) Error() string {
	if e.cause != nil {
		return e.Message + ": " + e.cause.Error()
	}
	return e.Message
}

func (e *Error) Unwrap() error { return e.cause }

// Passing says whether the same request may succeed a moment later.
func (e *Error) Passing() bool {
	return slices.Contains([]int{0, 429, 502, 503, 504}, e.Status)
}

// WriteOption changes how one write is made.
type WriteOption func(body map[string]any)

// RetryKey is your own name for a write. Atom makes it once however often it
// is sent under it, for a day. Without it, each call has a new one.
func RetryKey(key string) WriteOption {
	return func(body map[string]any) { body["retry_key"] = key }
}

// ChangeOf is what to write to a field: Set, Null or Add. Without one, the
// field stays as it is, or a new record has its default.
type ChangeOf[T any] struct {
	to    any
	given bool
}

// Set writes a value.
func Set[T any](value T) ChangeOf[T] { return ChangeOf[T]{value, true} }

// Null empties a field that may be empty.
func Null[T any]() ChangeOf[T] { return ChangeOf[T]{nil, true} }

// Add adds to the number the record holds, or takes away from it.
func Add(amount int64) ChangeOf[int64] {
	return ChangeOf[int64]{map[string]int64{"add": amount}, true}
}

// IsZero says that there is no change.
func (c ChangeOf[T]) IsZero() bool { return !c.given }

func (c ChangeOf[T]) MarshalJSON() ([]byte, error) { return json.Marshal(c.to) }

// FieldOf is a field of a model, and what it holds.
type FieldOf[T any] struct{ name string }

// Named is a field of any type.
type Named interface{ named() string }

func (f FieldOf[T]) named() string { return f.name }

// Through is a field of the record that a reference names: its customer's
// region.
func Through[T any](ref FieldOf[ID], field FieldOf[T]) FieldOf[T] {
	return FieldOf[T]{ref.name + "." + field.name}
}

// Filter is what a record must be to be found.
type Filter struct{ body map[string]any }

func (f Filter) MarshalJSON() ([]byte, error) { return json.Marshal(f.body) }

func (f FieldOf[T]) is(op string, value T) Filter {
	return Filter{map[string]any{"field": f.name, "op": op, "value": value}}
}

func (f FieldOf[T]) Eq(value T) Filter { return f.is("eq", value) }
func (f FieldOf[T]) Ne(value T) Filter { return f.is("ne", value) }
func (f FieldOf[T]) Lt(value T) Filter { return f.is("lt", value) }
func (f FieldOf[T]) Le(value T) Filter { return f.is("le", value) }
func (f FieldOf[T]) Gt(value T) Filter { return f.is("gt", value) }
func (f FieldOf[T]) Ge(value T) Filter { return f.is("ge", value) }

// In finds the records whose field is one of these.
func (f FieldOf[T]) In(values ...T) Filter {
	return Filter{map[string]any{"field": f.name, "op": "in", "values": list(values)}}
}

func (f FieldOf[T]) IsNull() Filter {
	return Filter{map[string]any{"field": f.name, "op": "is_null"}}
}

func (f FieldOf[T]) NotNull() Filter {
	return Filter{map[string]any{"field": f.name, "op": "not_null"}}
}

// Sort is an order of records.
type Sort struct {
	field string
	desc  bool
}

func (f FieldOf[T]) Asc() Sort  { return Sort{f.name, false} }
func (f FieldOf[T]) Desc() Sort { return Sort{f.name, true} }

// SortBy is an order of a summary: by "count", or by "sum.price".
func SortBy(field string, desc bool) Sort { return Sort{field, desc} }

// Query says which records, and what of them.
type Query struct {
	// All of them hold.
	Where []Filter
	// Words to find in the fields marked @search.
	Search string
	Sort   Sort
	// The fields to return, all without it. The others are empty in the answer.
	// With one of another record, Through a reference, that record comes along.
	Fields []Named
	// References whose records come along.
	Joins []FieldOf[ID]
	// 50 without it, 1000 at most.
	Limit int
	// The Next of the page before.
	After *Next
	// Also count every record the caller may read.
	Total bool
}

// Next says where a page ended.
type Next struct {
	ID   ID              `json:"id"`
	Sort json.RawMessage `json:"sort,omitempty"`
}

// PageOf is a page of records.
type PageOf[R any] struct {
	Items []R
	// Send it as After for the page that follows. Nil: this is the last.
	Next  *Next
	Total *int64
}

func (q Query) body(model string) map[string]any {
	fields := names(q.Fields)
	for _, field := range fields {
		// The id says whether there is a record, for the caller.
		if ref, _, ok := strings.Cut(field, "."); ok && !slices.Contains(fields, ref+".id") {
			fields = append(fields, ref+".id")
		}
	}
	body := map[string]any{"model": model, "filters": list(q.Where), "joins": names(q.Joins), "fields": fields, "total": q.Total}
	if q.After != nil {
		body["after"] = q.After
	}
	return found(body, q.Search, q.Sort, q.Limit)
}

func found(body map[string]any, search string, sort Sort, limit int) map[string]any {
	if search != "" {
		body["search"] = search
	}
	if sort.field != "" {
		body["sort"] = map[string]any{"field": sort.field, "desc": sort.desc}
	}
	if limit != 0 {
		body["limit"] = limit
	}
	return body
}

func names[N Named](fields []N) []string {
	names := make([]string, len(fields))
	for i, f := range fields {
		names[i] = f.named()
	}
	return names
}

// list is never null.
func list[T any](all []T) []T {
	if all == nil {
		return []T{}
	}
	return all
}

// SummaryOf says what to count and add up.
type SummaryOf struct {
	Where  []Filter
	Search string
	// One group for each value of these. One group of all without it.
	By   []Named
	Sum  []FieldOf[int64]
	Avg  []FieldOf[int64]
	Min  []FieldOf[int64]
	Max  []FieldOf[int64]
	Sort Sort
	// 50 groups without it, 1000 at most.
	Limit int
}

// SummaryGroup is one group of a summary, each number by its field's name.
type SummaryGroup struct {
	// Each a string, a bool, an int64 or nil.
	By    map[string]any      `json:"by"`
	Count int64               `json:"count"`
	Sum   map[string]*int64   `json:"sum"`
	Avg   map[string]*float64 `json:"avg"`
	Min   map[string]*int64   `json:"min"`
	Max   map[string]*int64   `json:"max"`
}

func (g *SummaryGroup) UnmarshalJSON(raw []byte) error {
	type plain SummaryGroup
	decoder := json.NewDecoder(bytes.NewReader(raw))
	// Not as floats, which round a large one.
	decoder.UseNumber()
	err := decoder.Decode((*plain)(g))
	for name, value := range g.By {
		if number, ok := value.(json.Number); ok && err == nil {
			g.By[name], err = number.Int64()
		}
	}
	return err
}

// Made is the record that a write made or changed.
type Made struct {
	ID ID `json:"id"`
	// What it is at now, for a model that counts its changes.
	Revision *int64 `json:"revision"`
}

// Write is one write of a group: see Creating, Updating and Deleting.
type Write struct{ body map[string]any }

func (w Write) MarshalJSON() ([]byte, error) { return json.Marshal(w.body) }

type conn struct{ to Config }

type records struct {
	conn  *conn
	model string
}

func (r records) body(more map[string]any) map[string]any {
	body := map[string]any{"model": r.model}
	maps.Copy(body, more)
	return body
}

type reads[R any] struct{ of records }

// List is the records the caller may read, a page at a time.
func (r reads[R]) List(ctx context.Context, q Query) (PageOf[R], error) {
	var raw struct {
		Items []json.RawMessage
		Next  *Next
		Total *int64
	}
	page := PageOf[R]{}
	if err := r.of.conn.post(ctx, "/app/list", q.body(r.of.model), &raw); err != nil {
		return page, err
	}
	page.Items, page.Next, page.Total = make([]R, len(raw.Items)), raw.Next, raw.Total
	for i, item := range raw.Items {
		if err := read(item, &page.Items[i]); err != nil {
			return page, err
		}
	}
	return page, nil
}

// All is all of them, one after another, whatever the Limit of a page.
func (r reads[R]) All(ctx context.Context, q Query) iter.Seq2[R, error] {
	return func(yield func(R, error) bool) {
		for {
			page, err := r.List(ctx, q)
			if err != nil {
				var none R
				yield(none, err)
				return
			}
			for _, item := range page.Items {
				if !yield(item, nil) {
					return
				}
			}
			if q.After = page.Next; q.After == nil {
				return
			}
		}
	}
}

// Get is one record, with those its references name in joins. Nil without an
// error: it is not there, or not the caller's to read.
func (r reads[R]) Get(ctx context.Context, id ID, joins ...FieldOf[ID]) (*R, error) {
	var raw json.RawMessage
	err := r.of.conn.post(ctx, "/app/get", r.of.body(map[string]any{"id": id, "joins": names(joins)}), &raw)
	if no, ok := err.(*Error); ok && no.Status == http.StatusNotFound {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	record := new(R)
	return record, read(raw, record)
}

// Summary is the records the caller may read, counted and added up.
func (r reads[R]) Summary(ctx context.Context, of SummaryOf) ([]SummaryGroup, error) {
	body := r.of.body(map[string]any{
		"filters": list(of.Where), "by": names(of.By),
		"sum": names(of.Sum), "avg": names(of.Avg), "min": names(of.Min), "max": names(of.Max),
	})
	var groups struct{ Items []SummaryGroup }
	err := r.of.conn.post(ctx, "/app/summary", found(body, of.Search, of.Sort, of.Limit), &groups)
	return groups.Items, err
}

// Check says whether the caller may do an action on a record: "update",
// "update.price", or one of the app's own.
func (r reads[R]) Check(ctx context.Context, id ID, action string) (bool, error) {
	var said struct{ Allowed bool }
	err := r.of.conn.post(ctx, "/app/check", r.of.body(map[string]any{"id": id, "action": action}), &said)
	return said.Allowed, err
}

// CheckFor says whether someone else may. The caller needs check_access.
func (r reads[R]) CheckFor(ctx context.Context, subject, id ID, action string) (bool, error) {
	var said struct{ Allowed bool }
	err := r.of.conn.post(ctx, "/authz/check", r.of.body(map[string]any{"subject_id": subject, "id": id, "action": action}), &said)
	return said.Allowed, err
}

// rows holds the records that came along with one, as `customer.name`.
type rows struct{ joined map[string]json.RawMessage }

func (r *rows) keep(raw json.RawMessage) error { return json.Unmarshal(raw, &r.joined) }

func read(raw json.RawMessage, record any) error {
	err := json.Unmarshal(raw, record)
	// A record without a join has no name with a dot in it.
	if with, ok := record.(interface{ keep(json.RawMessage) error }); err == nil && ok && bytes.Contains(raw, []byte(`.id"`)) {
		err = with.keep(raw)
	}
	if err != nil {
		return &Error{Code: "ANSWER", Message: "Atom's answer is not what this client was made for", Status: http.StatusOK, cause: err}
	}
	return nil
}

func joined[R any](r rows, ref string) *R {
	one := map[string]json.RawMessage{}
	for name, value := range r.joined {
		if field, ok := strings.CutPrefix(name, ref+"."); ok {
			one[field] = value
		}
	}
	if id, ok := one["id"]; !ok || string(id) == "null" {
		return nil
	}
	record := new(R)
	raw, err := json.Marshal(one)
	if err != nil || json.Unmarshal(raw, record) != nil {
		return nil
	}
	return record
}

type creates[N any] struct{ of records }

func (r creates[N]) Create(ctx context.Context, values N, options ...WriteOption) (Made, error) {
	return r.of.conn.write(ctx, "/app/create", r.of.body(map[string]any{"values": values}), options)
}

// Creating is the same as part of a group, for Atom.Write.
func (r creates[N]) Creating(values N) Write {
	return Write{r.of.body(map[string]any{"op": "create", "values": values})}
}

type updates[U any] struct{ of records }

func (r updates[U]) Update(ctx context.Context, id ID, values U, options ...WriteOption) (Made, error) {
	return r.of.conn.write(ctx, "/app/update", r.of.body(map[string]any{"id": id, "values": values}), options)
}

// Updating is the same as part of a group, for Atom.Write.
func (r updates[U]) Updating(id ID, values U) Write {
	return Write{r.of.body(map[string]any{"op": "update", "id": id, "values": values})}
}

type countedUpdates[U any] struct{ of records }

// Update takes the revision that was read, so that nobody's change is lost.
func (r countedUpdates[U]) Update(ctx context.Context, id ID, revision int64, values U, options ...WriteOption) (Made, error) {
	return r.of.conn.write(ctx, "/app/update", r.of.body(map[string]any{"id": id, "expected_revision": revision, "values": values}), options)
}

// Updating is the same as part of a group, for Atom.Write.
func (r countedUpdates[U]) Updating(id ID, revision int64, values U) Write {
	return Write{r.of.body(map[string]any{"op": "update", "id": id, "expected_revision": revision, "values": values})}
}

type deletes struct{ of records }

func (r deletes) Delete(ctx context.Context, id ID, options ...WriteOption) error {
	_, err := r.of.conn.write(ctx, "/app/delete", r.of.body(map[string]any{"id": id}), options)
	return err
}

// Deleting is the same as part of a group, for Atom.Write.
func (r deletes) Deleting(id ID) Write {
	return Write{r.of.body(map[string]any{"op": "delete", "id": id})}
}

type countedDeletes struct{ of records }

// Delete takes the revision that was read, so that nobody's change is lost.
func (r countedDeletes) Delete(ctx context.Context, id ID, revision int64, options ...WriteOption) error {
	_, err := r.of.conn.write(ctx, "/app/delete", r.of.body(map[string]any{"id": id, "expected_revision": revision}), options)
	return err
}

// Deleting is the same as part of a group, for Atom.Write.
func (r countedDeletes) Deleting(id ID, revision int64) Write {
	return Write{r.of.body(map[string]any{"op": "delete", "id": id, "expected_revision": revision})}
}

// SetOf is a set of a record, such as a project's members.
type SetOf struct {
	of    records
	field string
}

func (s SetOf) change(ctx context.Context, id, member ID, remove bool, options []WriteOption) (Made, error) {
	return s.of.conn.write(ctx, "/app/members", s.of.body(map[string]any{"id": id, "field": s.field, "member": member, "remove": remove}), options)
}

// Add adds to the set. For a model that counts its changes, say At which
// revision it was read.
func (s SetOf) Add(ctx context.Context, id, member ID, options ...WriteOption) (Made, error) {
	return s.change(ctx, id, member, false, options)
}

// Remove takes out of the set.
func (s SetOf) Remove(ctx context.Context, id, member ID, options ...WriteOption) (Made, error) {
	return s.change(ctx, id, member, true, options)
}

// Adding is adding to the set as part of a group, for Atom.Write.
func (s SetOf) Adding(id, member ID, options ...WriteOption) Write {
	return s.part(id, member, false, options)
}

// Removing is taking out of the set as part of a group, for Atom.Write.
func (s SetOf) Removing(id, member ID, options ...WriteOption) Write {
	return s.part(id, member, true, options)
}

func (s SetOf) part(id, member ID, remove bool, options []WriteOption) Write {
	body := s.of.body(map[string]any{"op": "members", "id": id, "field": s.field, "member": member, "remove": remove})
	for _, option := range options {
		option(body)
	}
	return Write{body}
}

// At is the revision a record was read at.
func At(revision int64) WriteOption {
	return func(body map[string]any) { body["expected_revision"] = revision }
}

// Members is who is in the set of a record. Send next as after for the page
// that follows; it is empty on the last.
func (s SetOf) Members(ctx context.Context, id, after ID) (members []ID, next ID, err error) {
	query := url.Values{"model": {s.of.model}, "id": {string(id)}, "field": {s.field}}
	if after != "" {
		query.Set("after", string(after))
	}
	var page struct {
		Items []struct{ ID ID }
		Next  *ID
	}
	err = s.of.conn.get(ctx, "/app/members", query, &page)
	for _, item := range page.Items {
		members = append(members, item.ID)
	}
	if page.Next != nil {
		next = *page.Next
	}
	return members, next, err
}

// ShareOf is one share of a record.
type ShareOf struct {
	ID ID `json:"id"`
	// What it is shared as.
	As        string `json:"grant"`
	Principal *ID    `json:"principal_id"`
	GroupType string `json:"group_type"`
	Group     *ID    `json:"group_id"`
	// Seconds since 1970.
	ExpiresAt *int64 `json:"expires_at"`
}

// Sharee is who a record is shared with.
type Sharee struct{ body map[string]any }

// WithCaller is one caller, by kind: "human".
func WithCaller(kind string, id ID) Sharee {
	return Sharee{map[string]any{"principal": map[string]any{"type": kind, "id": id}}}
}

// WithGroup is a group of callers, by its model.
func WithGroup(model string, id ID) Sharee {
	return Sharee{map[string]any{"group": map[string]any{"type": model, "id": id}}}
}

// Until is when a share ends, in seconds since 1970.
func (s Sharee) Until(time int64) Sharee {
	body := maps.Clone(s.body)
	body["expires_at"] = time
	return Sharee{body}
}

type shares struct{ of records }

// Shares is who a record is shared with.
func (r shares) Shares(ctx context.Context, id ID) ([]ShareOf, error) {
	var page struct{ Items []ShareOf }
	err := r.of.conn.get(ctx, "/app/grants", url.Values{"resource_type": {r.of.model}, "resource_id": {string(id)}}, &page)
	return page.Items, err
}

// Share shares a record as one of the app's grants.
func (r shares) Share(ctx context.Context, id ID, as string, with Sharee) (ID, error) {
	body := map[string]any{"template": as, "resource": map[string]any{"type": r.of.model, "id": id}}
	maps.Copy(body, with.body)
	var made Made
	err := r.of.conn.send(ctx, "POST", "/app/grants", body, &made, false)
	return made.ID, err
}

// Unshare takes a share back.
func (r shares) Unshare(ctx context.Context, share ID) error {
	path := "/app/grants/" + url.PathEscape(string(share))
	if tenant := r.of.conn.to.Tenant; tenant != "" {
		path += "?tenant_id=" + url.QueryEscape(string(tenant))
	}
	return r.of.conn.call(ctx, "DELETE", path, nil, nil, false)
}

// New is the app's API for one caller.
func New(config Config) *Atom { return over(&conn{config}) }

// As is the same for a caller with another token.
func (a *Atom) As(token string) *Atom {
	to := a.conn.to
	to.Token = token
	return New(to)
}

// In is the same in another tenant.
func (a *Atom) In(tenant ID) *Atom {
	to := a.conn.to
	to.Tenant = tenant
	return New(to)
}

// Write makes several writes, in order: all of them, or none.
func (a *Atom) Write(ctx context.Context, writes []Write, options ...WriteOption) ([]Made, error) {
	var made struct{ Items []Made }
	err := a.conn.once(ctx, "/app/write", map[string]any{"writes": writes}, options, &made)
	return made.Items, err
}

// OwnTenant is a tenant that the caller may see.
type OwnTenant struct {
	ID   ID     `json:"id"`
	Name string `json:"name"`
}

// Tenants is those the caller may see.
func (a *Atom) Tenants(ctx context.Context) ([]OwnTenant, error) {
	var all []OwnTenant
	for {
		var page struct {
			Items []OwnTenant
			Total int
		}
		// The oldest first: one made meanwhile comes last.
		path := fmt.Sprintf("/tenants?order=created_at&dir=asc&limit=100&offset=%d", len(all))
		if err := a.Call(ctx, "GET", path, nil, &page); err != nil {
			return nil, err
		}
		all = append(all, page.Items...)
		if len(page.Items) == 0 || len(all) >= page.Total {
			return all, nil
		}
	}
}

// Roles is the caller's roles in a tenant.
func (a *Atom) Roles(ctx context.Context, tenant ID) ([]string, error) {
	var held struct{ Roles []string }
	err := a.Call(ctx, "GET", "/tenants/"+url.PathEscape(string(tenant))+"/my-roles", nil, &held)
	return held.Roles, err
}

// SignedIn is what signing in gives.
type SignedIn struct {
	Token     string    `json:"token"`
	Caller    ID        `json:"entity_id"`
	ExpiresAt time.Time `json:"expires_at"`
}

// SignIn signs a person in. Go on with As(signed.Token).
func (a *Atom) SignIn(ctx context.Context, identifier, secret string) (SignedIn, error) {
	var signed SignedIn
	err := a.Call(ctx, "POST", "/auth/login", map[string]string{"identifier": identifier, "secret": secret}, &signed)
	return signed, err
}

// Call is any other call of Atom's API. It is sent again only if it reads:
// where no answer comes, nobody knows whether Atom did it.
func (a *Atom) Call(ctx context.Context, method, path string, body, into any) error {
	return a.conn.call(ctx, method, path, body, into, method == http.MethodGet)
}

func (c *conn) get(ctx context.Context, path string, query url.Values, into any) error {
	if c.to.Tenant != "" {
		query.Set("tenant_id", string(c.to.Tenant))
	}
	return c.call(ctx, "GET", path+"?"+query.Encode(), nil, into, true)
}

func (c *conn) post(ctx context.Context, path string, body map[string]any, into any) error {
	return c.send(ctx, "POST", path, body, into, true)
}

func (c *conn) send(ctx context.Context, method, path string, body map[string]any, into any, again bool) error {
	if c.to.Tenant != "" {
		body["tenant_id"] = c.to.Tenant
	}
	return c.call(ctx, method, path, body, into, again)
}

// once makes a write under a key of its own: however often it is sent, it is
// made once.
func (c *conn) once(ctx context.Context, path string, body map[string]any, options []WriteOption, into any) error {
	body["retry_key"] = rand.Text()
	for _, option := range options {
		option(body)
	}
	return c.post(ctx, path, body, into)
}

func (c *conn) write(ctx context.Context, path string, body map[string]any, options []WriteOption) (Made, error) {
	var made Made
	err := c.once(ctx, path, body, options, &made)
	return made, err
}

func (c *conn) execute(ctx context.Context, operation string, id ID, input any, options []WriteOption) (ID, error) {
	made, err := c.write(ctx, "/app/execute", map[string]any{"operation": operation, "id": id, "input": input}, options)
	return made.ID, err
}

var patient = &http.Client{Timeout: 30 * time.Second}

func (c *conn) call(ctx context.Context, method, path string, body, into any, again bool) error {
	var sent []byte
	if body != nil {
		var err error
		if sent, err = json.Marshal(body); err != nil {
			return err
		}
	}
	retries := c.to.Retries
	if retries == 0 {
		retries = 2
	}
	for tries := 0; ; tries++ {
		no := c.try(ctx, method, path, sent, into)
		if no == nil {
			return nil
		}
		wait := no.RetryAfter
		if wait == 0 {
			wait = time.Duration(float64(200*time.Millisecond) * float64(int(1)<<tries) * (1 + mathrand.Float64()))
		}
		// Not longer than a person waits.
		if !again || !no.Passing() || tries >= retries || wait > 5*time.Second || ctx.Err() != nil {
			return no
		}
		select {
		case <-ctx.Done():
			return no
		case <-time.After(wait):
		}
	}
}

func (c *conn) try(ctx context.Context, method, path string, sent []byte, into any) *Error {
	silent := func(err error) *Error {
		return &Error{Code: "NO_ANSWER", Message: "Atom did not answer", cause: err}
	}
	request, err := http.NewRequestWithContext(ctx, method, strings.TrimSuffix(c.to.URL, "/")+path, bytes.NewReader(sent))
	if err != nil {
		return silent(err)
	}
	if sent != nil {
		request.Header.Set("Content-Type", "application/json")
	}
	if c.to.Token != "" {
		request.Header.Set("Authorization", "Bearer "+c.to.Token)
	}
	client := c.to.HTTP
	if client == nil {
		client = patient
	}
	answer, err := client.Do(request)
	if err != nil {
		return silent(err)
	}
	defer answer.Body.Close()
	said, err := io.ReadAll(answer.Body)
	if err != nil {
		return silent(err)
	}
	if answer.StatusCode >= 300 {
		no := &Error{Status: answer.StatusCode, Code: "HTTP", Message: fmt.Sprintf("Atom answered %d", answer.StatusCode)}
		var why struct {
			Error, Code string
			Revision    *int64
		}
		if json.Unmarshal(said, &why) == nil && why.Error != "" {
			no.Message, no.Code, no.Revision = why.Error, why.Code, why.Revision
		}
		if seconds, err := strconv.Atoi(answer.Header.Get("Retry-After")); err == nil {
			no.RetryAfter = time.Duration(seconds) * time.Second
		}
		return no
	}
	if into == nil || len(bytes.TrimSpace(said)) == 0 {
		return nil
	}
	if err := json.Unmarshal(said, into); err != nil {
		return &Error{Status: answer.StatusCode, Code: "ANSWER", Message: "Atom's answer is not what this client was made for", cause: err}
	}
	return nil
}
