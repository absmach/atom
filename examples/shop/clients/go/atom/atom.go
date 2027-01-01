// Code generated from the app's models; DO NOT EDIT.

//go:build go1.24

// Package atom is the client of this app's API, from its models: change those.
//
//	client := atom.New(atom.Config{URL: "http://localhost:8080", Token: token})
package atom

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"iter"
	"log/slog"
	"maps"
	mathrand "math/rand/v2"
	"net/http"
	"net/url"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"
)

// Atom is the app's API, for one caller.
type Atom struct {
	conn           *conn
	Human          humanRecords
	Device         deviceRecords
	ServiceAccount serviceAccountRecords
	Workload       workloadRecords
	Application    applicationRecords
	Agent          agentRecords
	Item           itemRecords
	Reservation    reservationRecords
	Shop           shopRecords
	File           fileRecords
}

func over(c *conn) *Atom {
	return &Atom{
		conn:           c,
		Human:          humanRecordsOver(records{c, "Human"}),
		Device:         deviceRecordsOver(records{c, "Device"}),
		ServiceAccount: serviceAccountRecordsOver(records{c, "ServiceAccount"}),
		Workload:       workloadRecordsOver(records{c, "Workload"}),
		Application:    applicationRecordsOver(records{c, "Application"}),
		Agent:          agentRecordsOver(records{c, "Agent"}),
		Item:           itemRecordsOver(records{c, "Item"}),
		Reservation:    reservationRecordsOver(records{c, "Reservation"}),
		Shop:           shopRecordsOver(records{c, "Shop"}),
		File:           fileRecordsOver(records{c, "File"}),
	}
}

// HumanStatus is one of these.
type HumanStatus string

const (
	HumanStatusActive    HumanStatus = "active"
	HumanStatusInactive  HumanStatus = "inactive"
	HumanStatusSuspended HumanStatus = "suspended"
)

// DeviceStatus is one of these.
type DeviceStatus string

const (
	DeviceStatusActive    DeviceStatus = "active"
	DeviceStatusInactive  DeviceStatus = "inactive"
	DeviceStatusSuspended DeviceStatus = "suspended"
)

// ServiceAccountStatus is one of these.
type ServiceAccountStatus string

const (
	ServiceAccountStatusActive    ServiceAccountStatus = "active"
	ServiceAccountStatusInactive  ServiceAccountStatus = "inactive"
	ServiceAccountStatusSuspended ServiceAccountStatus = "suspended"
)

// WorkloadStatus is one of these.
type WorkloadStatus string

const (
	WorkloadStatusActive    WorkloadStatus = "active"
	WorkloadStatusInactive  WorkloadStatus = "inactive"
	WorkloadStatusSuspended WorkloadStatus = "suspended"
)

// ApplicationStatus is one of these.
type ApplicationStatus string

const (
	ApplicationStatusActive    ApplicationStatus = "active"
	ApplicationStatusInactive  ApplicationStatus = "inactive"
	ApplicationStatusSuspended ApplicationStatus = "suspended"
)

// AgentStatus is one of these.
type AgentStatus string

const (
	AgentStatusActive    AgentStatus = "active"
	AgentStatusInactive  AgentStatus = "inactive"
	AgentStatusSuspended AgentStatus = "suspended"
)

// ShopStatus is one of these.
type ShopStatus string

const (
	ShopStatusActive   ShopStatus = "active"
	ShopStatusInactive ShopStatus = "inactive"
	ShopStatusFrozen   ShopStatus = "frozen"
	ShopStatusDeleted  ShopStatus = "deleted"
)

// Human is a record of Human. What the caller may not read is nil.
type Human struct {
	ID ID `json:"id"`
	rows
	Name       string      `json:"name"`
	Status     HumanStatus `json:"status"`
	ManagedBy  *string     `json:"managed_by"`
	Alias      *string     `json:"alias"`
	ExternalID *string     `json:"external_id"`
	Revision   int64       `json:"revision"`
	Tenant     *ID         `json:"tenant"`
}

// TenantRecord is the record that tenant names, if the query joins it and the caller
// may read it.
func (r Human) TenantRecord() *Shop {
	return joined[Shop](r.rows, "tenant")
}

// HumanFields names the fields of Human, for a Query.
var HumanFields = struct {
	ID         FieldOf[Human, ID]
	Name       FieldOf[Human, string]
	Status     FieldOf[Human, HumanStatus]
	ManagedBy  FieldOf[Human, string]
	Alias      FieldOf[Human, string]
	ExternalID FieldOf[Human, string]
	Revision   FieldOf[Human, int64]
	Tenant     RefOf[Human, Shop]
}{
	ID:         field[Human, ID]("id"),
	Name:       field[Human, string]("name"),
	Status:     field[Human, HumanStatus]("status"),
	ManagedBy:  field[Human, string]("managed_by"),
	Alias:      field[Human, string]("alias"),
	ExternalID: field[Human, string]("external_id"),
	Revision:   field[Human, int64]("revision"),
	Tenant:     ref[Human, Shop]("tenant"),
}

// HumanUpdate is what a change of one takes: what is left out stays as it is.
type HumanUpdate struct {
	Name       ChangeOf[string] `json:"name,omitzero"`
	Alias      MaybeOf[string]  `json:"alias,omitzero"`
	ExternalID MaybeOf[string]  `json:"external_id,omitzero"`
}

type humanRecords struct {
	reads[Human]
	updates[HumanUpdate]
}

func humanRecordsOver(r records) humanRecords {
	return humanRecords{reads[Human]{r}, updates[HumanUpdate]{r}}
}

// Device is a record of Device. What the caller may not read is nil.
type Device struct {
	ID ID `json:"id"`
	rows
	Name       string       `json:"name"`
	Status     DeviceStatus `json:"status"`
	ManagedBy  *string      `json:"managed_by"`
	Alias      *string      `json:"alias"`
	ExternalID *string      `json:"external_id"`
	Revision   int64        `json:"revision"`
	Tenant     *ID          `json:"tenant"`
}

// TenantRecord is the record that tenant names, if the query joins it and the caller
// may read it.
func (r Device) TenantRecord() *Shop {
	return joined[Shop](r.rows, "tenant")
}

// DeviceFields names the fields of Device, for a Query.
var DeviceFields = struct {
	ID         FieldOf[Device, ID]
	Name       FieldOf[Device, string]
	Status     FieldOf[Device, DeviceStatus]
	ManagedBy  FieldOf[Device, string]
	Alias      FieldOf[Device, string]
	ExternalID FieldOf[Device, string]
	Revision   FieldOf[Device, int64]
	Tenant     RefOf[Device, Shop]
}{
	ID:         field[Device, ID]("id"),
	Name:       field[Device, string]("name"),
	Status:     field[Device, DeviceStatus]("status"),
	ManagedBy:  field[Device, string]("managed_by"),
	Alias:      field[Device, string]("alias"),
	ExternalID: field[Device, string]("external_id"),
	Revision:   field[Device, int64]("revision"),
	Tenant:     ref[Device, Shop]("tenant"),
}

// DeviceUpdate is what a change of one takes: what is left out stays as it is.
type DeviceUpdate struct {
	Name       ChangeOf[string] `json:"name,omitzero"`
	Alias      MaybeOf[string]  `json:"alias,omitzero"`
	ExternalID MaybeOf[string]  `json:"external_id,omitzero"`
}

type deviceRecords struct {
	reads[Device]
	updates[DeviceUpdate]
}

func deviceRecordsOver(r records) deviceRecords {
	return deviceRecords{reads[Device]{r}, updates[DeviceUpdate]{r}}
}

// ServiceAccount is a record of ServiceAccount. What the caller may not read is nil.
type ServiceAccount struct {
	ID ID `json:"id"`
	rows
	Name       string               `json:"name"`
	Status     ServiceAccountStatus `json:"status"`
	ManagedBy  *string              `json:"managed_by"`
	Alias      *string              `json:"alias"`
	ExternalID *string              `json:"external_id"`
	Revision   int64                `json:"revision"`
	Tenant     *ID                  `json:"tenant"`
}

// TenantRecord is the record that tenant names, if the query joins it and the caller
// may read it.
func (r ServiceAccount) TenantRecord() *Shop {
	return joined[Shop](r.rows, "tenant")
}

// ServiceAccountFields names the fields of ServiceAccount, for a Query.
var ServiceAccountFields = struct {
	ID         FieldOf[ServiceAccount, ID]
	Name       FieldOf[ServiceAccount, string]
	Status     FieldOf[ServiceAccount, ServiceAccountStatus]
	ManagedBy  FieldOf[ServiceAccount, string]
	Alias      FieldOf[ServiceAccount, string]
	ExternalID FieldOf[ServiceAccount, string]
	Revision   FieldOf[ServiceAccount, int64]
	Tenant     RefOf[ServiceAccount, Shop]
}{
	ID:         field[ServiceAccount, ID]("id"),
	Name:       field[ServiceAccount, string]("name"),
	Status:     field[ServiceAccount, ServiceAccountStatus]("status"),
	ManagedBy:  field[ServiceAccount, string]("managed_by"),
	Alias:      field[ServiceAccount, string]("alias"),
	ExternalID: field[ServiceAccount, string]("external_id"),
	Revision:   field[ServiceAccount, int64]("revision"),
	Tenant:     ref[ServiceAccount, Shop]("tenant"),
}

// ServiceAccountUpdate is what a change of one takes: what is left out stays as it is.
type ServiceAccountUpdate struct {
	Name       ChangeOf[string] `json:"name,omitzero"`
	Alias      MaybeOf[string]  `json:"alias,omitzero"`
	ExternalID MaybeOf[string]  `json:"external_id,omitzero"`
}

type serviceAccountRecords struct {
	reads[ServiceAccount]
	updates[ServiceAccountUpdate]
}

func serviceAccountRecordsOver(r records) serviceAccountRecords {
	return serviceAccountRecords{reads[ServiceAccount]{r}, updates[ServiceAccountUpdate]{r}}
}

// Workload is a record of Workload. What the caller may not read is nil.
type Workload struct {
	ID ID `json:"id"`
	rows
	Name       string         `json:"name"`
	Status     WorkloadStatus `json:"status"`
	ManagedBy  *string        `json:"managed_by"`
	Alias      *string        `json:"alias"`
	ExternalID *string        `json:"external_id"`
	Revision   int64          `json:"revision"`
	Tenant     *ID            `json:"tenant"`
}

// TenantRecord is the record that tenant names, if the query joins it and the caller
// may read it.
func (r Workload) TenantRecord() *Shop {
	return joined[Shop](r.rows, "tenant")
}

// WorkloadFields names the fields of Workload, for a Query.
var WorkloadFields = struct {
	ID         FieldOf[Workload, ID]
	Name       FieldOf[Workload, string]
	Status     FieldOf[Workload, WorkloadStatus]
	ManagedBy  FieldOf[Workload, string]
	Alias      FieldOf[Workload, string]
	ExternalID FieldOf[Workload, string]
	Revision   FieldOf[Workload, int64]
	Tenant     RefOf[Workload, Shop]
}{
	ID:         field[Workload, ID]("id"),
	Name:       field[Workload, string]("name"),
	Status:     field[Workload, WorkloadStatus]("status"),
	ManagedBy:  field[Workload, string]("managed_by"),
	Alias:      field[Workload, string]("alias"),
	ExternalID: field[Workload, string]("external_id"),
	Revision:   field[Workload, int64]("revision"),
	Tenant:     ref[Workload, Shop]("tenant"),
}

// WorkloadUpdate is what a change of one takes: what is left out stays as it is.
type WorkloadUpdate struct {
	Name       ChangeOf[string] `json:"name,omitzero"`
	Alias      MaybeOf[string]  `json:"alias,omitzero"`
	ExternalID MaybeOf[string]  `json:"external_id,omitzero"`
}

type workloadRecords struct {
	reads[Workload]
	updates[WorkloadUpdate]
}

func workloadRecordsOver(r records) workloadRecords {
	return workloadRecords{reads[Workload]{r}, updates[WorkloadUpdate]{r}}
}

// Application is a record of Application. What the caller may not read is nil.
type Application struct {
	ID ID `json:"id"`
	rows
	Name       string            `json:"name"`
	Status     ApplicationStatus `json:"status"`
	ManagedBy  *string           `json:"managed_by"`
	Alias      *string           `json:"alias"`
	ExternalID *string           `json:"external_id"`
	Revision   int64             `json:"revision"`
	Tenant     *ID               `json:"tenant"`
}

// TenantRecord is the record that tenant names, if the query joins it and the caller
// may read it.
func (r Application) TenantRecord() *Shop {
	return joined[Shop](r.rows, "tenant")
}

// ApplicationFields names the fields of Application, for a Query.
var ApplicationFields = struct {
	ID         FieldOf[Application, ID]
	Name       FieldOf[Application, string]
	Status     FieldOf[Application, ApplicationStatus]
	ManagedBy  FieldOf[Application, string]
	Alias      FieldOf[Application, string]
	ExternalID FieldOf[Application, string]
	Revision   FieldOf[Application, int64]
	Tenant     RefOf[Application, Shop]
}{
	ID:         field[Application, ID]("id"),
	Name:       field[Application, string]("name"),
	Status:     field[Application, ApplicationStatus]("status"),
	ManagedBy:  field[Application, string]("managed_by"),
	Alias:      field[Application, string]("alias"),
	ExternalID: field[Application, string]("external_id"),
	Revision:   field[Application, int64]("revision"),
	Tenant:     ref[Application, Shop]("tenant"),
}

// ApplicationUpdate is what a change of one takes: what is left out stays as it is.
type ApplicationUpdate struct {
	Name       ChangeOf[string] `json:"name,omitzero"`
	Alias      MaybeOf[string]  `json:"alias,omitzero"`
	ExternalID MaybeOf[string]  `json:"external_id,omitzero"`
}

type applicationRecords struct {
	reads[Application]
	updates[ApplicationUpdate]
}

func applicationRecordsOver(r records) applicationRecords {
	return applicationRecords{reads[Application]{r}, updates[ApplicationUpdate]{r}}
}

// Agent is a record of Agent. What the caller may not read is nil.
type Agent struct {
	ID ID `json:"id"`
	rows
	Name       string      `json:"name"`
	Status     AgentStatus `json:"status"`
	ManagedBy  *string     `json:"managed_by"`
	Alias      *string     `json:"alias"`
	ExternalID *string     `json:"external_id"`
	Revision   int64       `json:"revision"`
	Tenant     *ID         `json:"tenant"`
}

// TenantRecord is the record that tenant names, if the query joins it and the caller
// may read it.
func (r Agent) TenantRecord() *Shop {
	return joined[Shop](r.rows, "tenant")
}

// AgentFields names the fields of Agent, for a Query.
var AgentFields = struct {
	ID         FieldOf[Agent, ID]
	Name       FieldOf[Agent, string]
	Status     FieldOf[Agent, AgentStatus]
	ManagedBy  FieldOf[Agent, string]
	Alias      FieldOf[Agent, string]
	ExternalID FieldOf[Agent, string]
	Revision   FieldOf[Agent, int64]
	Tenant     RefOf[Agent, Shop]
}{
	ID:         field[Agent, ID]("id"),
	Name:       field[Agent, string]("name"),
	Status:     field[Agent, AgentStatus]("status"),
	ManagedBy:  field[Agent, string]("managed_by"),
	Alias:      field[Agent, string]("alias"),
	ExternalID: field[Agent, string]("external_id"),
	Revision:   field[Agent, int64]("revision"),
	Tenant:     ref[Agent, Shop]("tenant"),
}

// AgentUpdate is what a change of one takes: what is left out stays as it is.
type AgentUpdate struct {
	Name       ChangeOf[string] `json:"name,omitzero"`
	Alias      MaybeOf[string]  `json:"alias,omitzero"`
	ExternalID MaybeOf[string]  `json:"external_id,omitzero"`
}

type agentRecords struct {
	reads[Agent]
	updates[AgentUpdate]
}

func agentRecordsOver(r records) agentRecords {
	return agentRecords{reads[Agent]{r}, updates[AgentUpdate]{r}}
}

// Item is a record of Item. What the caller may not read is nil.
type Item struct {
	ID ID `json:"id"`
	rows
	Name    string `json:"name"`
	Price   int64  `json:"price"`
	Shop    ID     `json:"shop"`
	Stock   int64  `json:"stock"`
	Version int64  `json:"version"`
}

// ShopRecord is the record that shop names, if the query joins it and the caller
// may read it.
func (r Item) ShopRecord() *Shop {
	return joined[Shop](r.rows, "shop")
}

// ItemFields names the fields of Item, for a Query.
var ItemFields = struct {
	ID      FieldOf[Item, ID]
	Name    FieldOf[Item, string]
	Price   FieldOf[Item, int64]
	Shop    RefOf[Item, Shop]
	Stock   FieldOf[Item, int64]
	Version FieldOf[Item, int64]
}{
	ID:      field[Item, ID]("id"),
	Name:    field[Item, string]("name"),
	Price:   field[Item, int64]("price"),
	Shop:    ref[Item, Shop]("shop"),
	Stock:   field[Item, int64]("stock"),
	Version: field[Item, int64]("version"),
}

// ItemCreate is what a new one takes.
type ItemCreate struct {
	Name  string `json:"name"`
	Price int64  `json:"price"`
	Stock int64  `json:"stock"`
}

// ItemUpdate is what a change of one takes: what is left out stays as it is.
type ItemUpdate struct {
	Name  ChangeOf[string] `json:"name,omitzero"`
	Price Amount           `json:"price,omitzero"`
	Stock Amount           `json:"stock,omitzero"`
}

type itemRecords struct {
	reads[Item]
	creates[ItemCreate]
	countedUpdates[ItemUpdate]
	countedDeletes
}

func itemRecordsOver(r records) itemRecords {
	return itemRecords{reads[Item]{r}, creates[ItemCreate]{r}, countedUpdates[ItemUpdate]{r}, countedDeletes{r}}
}

// ItemReserve is what Item.reserve takes.
type ItemReserve struct {
	Note     MaybeOf[string] `json:"note,omitzero"`
	Quantity int64           `json:"quantity"`
}

// ItemReserveResult is what Item.reserve answers with.
type ItemReserveResult struct {
	Remaining   int64 `json:"remaining"`
	Reservation ID    `json:"reservation"`
	Total       int64 `json:"total"`
}

// Reserve is the operation Item.reserve, on the Item with this id. It answers with
// ItemReserveResult.
func (r itemRecords) Reserve(ctx context.Context, id ID, input ItemReserve, options ...WriteOption) (ItemReserveResult, error) {
	return execute[ItemReserveResult](ctx, r.reads.of.conn, "Item.reserve", id, input, options)
}

// Reservation is a record of Reservation. What the caller may not read is nil.
type Reservation struct {
	ID ID `json:"id"`
	rows
	Item     ID      `json:"item"`
	Note     *string `json:"note"`
	Owner    ID      `json:"owner"`
	Paid     bool    `json:"paid"`
	Quantity int64   `json:"quantity"`
	Shop     ID      `json:"shop"`
	Total    int64   `json:"total"`
}

// ItemRecord is the record that item names, if the query joins it and the caller
// may read it.
func (r Reservation) ItemRecord() *Item {
	return joined[Item](r.rows, "item")
}

// OwnerRecord is the record that owner names, if the query joins it and the caller
// may read it.
func (r Reservation) OwnerRecord() *Human {
	return joined[Human](r.rows, "owner")
}

// ShopRecord is the record that shop names, if the query joins it and the caller
// may read it.
func (r Reservation) ShopRecord() *Shop {
	return joined[Shop](r.rows, "shop")
}

// ReservationFields names the fields of Reservation, for a Query.
var ReservationFields = struct {
	ID       FieldOf[Reservation, ID]
	Item     RefOf[Reservation, Item]
	Note     FieldOf[Reservation, string]
	Owner    RefOf[Reservation, Human]
	Paid     FieldOf[Reservation, bool]
	Quantity FieldOf[Reservation, int64]
	Shop     RefOf[Reservation, Shop]
	Total    FieldOf[Reservation, int64]
}{
	ID:       field[Reservation, ID]("id"),
	Item:     ref[Reservation, Item]("item"),
	Note:     field[Reservation, string]("note"),
	Owner:    ref[Reservation, Human]("owner"),
	Paid:     field[Reservation, bool]("paid"),
	Quantity: field[Reservation, int64]("quantity"),
	Shop:     ref[Reservation, Shop]("shop"),
	Total:    field[Reservation, int64]("total"),
}

// ReservationUpdate is what a change of one takes: what is left out stays as it is.
type ReservationUpdate struct {
	Item     ChangeOf[ID]    `json:"item,omitzero"`
	Note     MaybeOf[string] `json:"note,omitzero"`
	Owner    ChangeOf[ID]    `json:"owner,omitzero"`
	Paid     ChangeOf[bool]  `json:"paid,omitzero"`
	Quantity Amount          `json:"quantity,omitzero"`
	Total    Amount          `json:"total,omitzero"`
}

type reservationRecords struct {
	reads[Reservation]
	updates[ReservationUpdate]
}

func reservationRecordsOver(r records) reservationRecords {
	return reservationRecords{reads[Reservation]{r}, updates[ReservationUpdate]{r}}
}

// Release is the operation Reservation.release, on the Reservation with this id. It answers with
// bool.
func (r reservationRecords) Release(ctx context.Context, id ID, options ...WriteOption) (bool, error) {
	return execute[bool](ctx, r.reads.of.conn, "Reservation.release", id, struct{}{}, options)
}

// Shop is a record of Shop. What the caller may not read is nil.
type Shop struct {
	ID        ID         `json:"id"`
	Name      string     `json:"name"`
	TimeZone  *string    `json:"time_zone"`
	Alias     *string    `json:"alias"`
	Status    ShopStatus `json:"status"`
	ManagedBy *string    `json:"managed_by"`
}

// ShopFields names the fields of Shop, for a Query.
var ShopFields = struct {
	ID        FieldOf[Shop, ID]
	Name      FieldOf[Shop, string]
	TimeZone  FieldOf[Shop, string]
	Alias     FieldOf[Shop, string]
	Status    FieldOf[Shop, ShopStatus]
	ManagedBy FieldOf[Shop, string]
}{
	ID:        field[Shop, ID]("id"),
	Name:      field[Shop, string]("name"),
	TimeZone:  field[Shop, string]("time_zone"),
	Alias:     field[Shop, string]("alias"),
	Status:    field[Shop, ShopStatus]("status"),
	ManagedBy: field[Shop, string]("managed_by"),
}

// ShopUpdate is what a change of one takes: what is left out stays as it is.
type ShopUpdate struct {
	Name     ChangeOf[string] `json:"name,omitzero"`
	TimeZone MaybeOf[string]  `json:"time_zone,omitzero"`
	Alias    MaybeOf[string]  `json:"alias,omitzero"`
}

type shopRecords struct {
	reads[Shop]
	updates[ShopUpdate]
}

func shopRecordsOver(r records) shopRecords {
	return shopRecords{reads[Shop]{r}, updates[ShopUpdate]{r}}
}

// File is a record of File. What the caller may not read is nil.
type File struct {
	ID ID `json:"id"`
	rows
	Alias  *string `json:"alias"`
	Name   *string `json:"name"`
	Public bool    `json:"public"`
	Tenant *ID     `json:"tenant"`
}

// TenantRecord is the record that tenant names, if the query joins it and the caller
// may read it.
func (r File) TenantRecord() *Shop {
	return joined[Shop](r.rows, "tenant")
}

// FileFields names the fields of File, for a Query.
var FileFields = struct {
	ID     FieldOf[File, ID]
	Alias  FieldOf[File, string]
	Name   FieldOf[File, string]
	Public FieldOf[File, bool]
	Tenant RefOf[File, Shop]
}{
	ID:     field[File, ID]("id"),
	Alias:  field[File, string]("alias"),
	Name:   field[File, string]("name"),
	Public: field[File, bool]("public"),
	Tenant: ref[File, Shop]("tenant"),
}

// FileUpdate is what a change of one takes: what is left out stays as it is.
type FileUpdate struct {
	Alias  MaybeOf[string] `json:"alias,omitzero"`
	Name   MaybeOf[string] `json:"name,omitzero"`
	Public ChangeOf[bool]  `json:"public,omitzero"`
}

type fileRecords struct {
	reads[File]
	updates[FileUpdate]
	deletes
}

func fileRecordsOver(r records) fileRecords {
	return fileRecords{reads[File]{r}, updates[FileUpdate]{r}, deletes{r}}
}

// JobHandlers is the jobs that the app leaves to a server of its own, each with
// what does it. One without is for another server.
type JobHandlers struct {
}

func (h JobHandlers) all() map[string]func(context.Context, *TakenJob) error {
	all := map[string]func(context.Context, *TakenJob) error{}
	return all
}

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

// Time is seconds since 1970, in UTC.
type Time int64

// TimeOf is t as Atom keeps it, to the second.
func TimeOf(t time.Time) Time { return Time(t.Unix()) }

func (t Time) Time() time.Time { return time.Unix(int64(t), 0).UTC() }

// ChangeOf is what to write to a field: Set. Without one, the field stays as
// it is, or a new record has its default.
type ChangeOf[T any] interface{ changes(T) }

// MaybeOf is what to write to a field that may be empty: Set or Null.
type MaybeOf[T any] interface{ empties(T) }

// Amount is what to write to a number that may be added to: Set or Add.
type Amount interface{ adds(int64) }

type set[T any] struct{ to T }

func (set[T]) changes(T) {}
func (set[T]) empties(T) {}
func (set[T]) adds(T)    {}

func (s set[T]) MarshalJSON() ([]byte, error) { return json.Marshal(s.to) }

type null[T any] struct{}

func (null[T]) empties(T) {}

func (null[T]) MarshalJSON() ([]byte, error) { return []byte("null"), nil }

type added int64

func (added) adds(int64) {}

func (a added) MarshalJSON() ([]byte, error) { return json.Marshal(map[string]int64{"add": int64(a)}) }

// Set writes a value.
func Set[T any](value T) set[T] { return set[T]{value} }

// Null empties a field that may be empty.
func Null[T any]() MaybeOf[T] { return null[T]{} }

// Add adds to the number the record holds, or takes away from it.
func Add(amount int64) Amount { return added(amount) }

// Named is a field of the records of M, whatever it holds.
type Named[M any] interface {
	named() string
	of(M)
}

// Grouping is a field that a summary can make groups of.
type Grouping[M any] interface {
	Named[M]
	groups()
}

// Holding is a field that holds a T: one of M, or Through a reference.
type Holding[M, T any] interface {
	Grouping[M]
	holds(T)
}

type part[M any] struct{ path string }

func (p part[M]) named() string { return p.path }
func (part[M]) of(M)            {}

// IsNull finds the records where it is empty, or the caller may not read it.
func (p part[M]) IsNull() Filter[M] {
	return Filter[M]{map[string]any{"field": p.path, "op": "is_null"}}
}

func (p part[M]) NotNull() Filter[M] {
	return Filter[M]{map[string]any{"field": p.path, "op": "not_null"}}
}

// DataOf is a field of JSON. There is no comparing it.
type DataOf[M any] struct{ part[M] }

// KindOf is the kind of the caller that another field names.
type KindOf[M any] struct{ kind string }

func (k KindOf[M]) named() string { return k.kind }
func (KindOf[M]) of(M)            {}
func (KindOf[M]) groups()         {}

// MembersOf is a set, or the records that name this one.
type MembersOf[M any] struct{ is part[M] }

// Has finds the records with this member.
func (s MembersOf[M]) Has(member ID) Filter[M] { return holding[M, ID]{s.is}.Eq(member) }

// HasAny finds the records with one of these members at least.
func (s MembersOf[M]) HasAny(members ...ID) Filter[M] { return holding[M, ID]{s.is}.In(members...) }

func (s MembersOf[M]) IsEmpty() Filter[M]  { return s.is.IsNull() }
func (s MembersOf[M]) NotEmpty() Filter[M] { return s.is.NotNull() }

// OwnSetOf is a set of M, whose members a Query can bring.
type OwnSetOf[M any] struct{ MembersOf[M] }

func (s OwnSetOf[M]) named() string { return s.is.path }

type holding[M, T any] struct{ part[M] }

func (holding[M, T]) groups() {}
func (holding[M, T]) holds(T) {}

// FieldOf is a field of M that holds a T.
type FieldOf[M, T any] struct{ holding[M, T] }

func (FieldOf[M, T]) own() {}

// RefOf is a field of M that names a record of N.
type RefOf[M, N any] struct{ FieldOf[M, ID] }

func (RefOf[M, N]) joins() {}

// Joining is a reference, whatever it names a record of.
type Joining[M any] interface {
	Named[M]
	joins()
}

// PathOf is a field of the record that a reference of M names.
type PathOf[M, T any] struct{ holding[M, T] }

func field[M, T any](of string) FieldOf[M, T] { return FieldOf[M, T]{holding[M, T]{part[M]{of}}} }

func ref[M, N any](of string) RefOf[M, N] { return RefOf[M, N]{field[M, ID](of)} }

// Through is a field of the record that a reference names: its customer's
// region.
func Through[M, N, T any](ref RefOf[M, N], field interface {
	Holding[N, T]
	own()
}) PathOf[M, T] {
	return PathOf[M, T]{holding[M, T]{part[M]{ref.named() + "." + field.named()}}}
}

// Filter is what a record must be to be found.
type Filter[M any] struct{ body map[string]any }

func (f Filter[M]) MarshalJSON() ([]byte, error) { return json.Marshal(f.body) }

func (f holding[M, T]) is(op string, value T) Filter[M] {
	return Filter[M]{map[string]any{"field": f.path, "op": op, "value": value}}
}

func (f holding[M, T]) Eq(value T) Filter[M] { return f.is("eq", value) }
func (f holding[M, T]) Ne(value T) Filter[M] { return f.is("ne", value) }
func (f holding[M, T]) Lt(value T) Filter[M] { return f.is("lt", value) }
func (f holding[M, T]) Le(value T) Filter[M] { return f.is("le", value) }
func (f holding[M, T]) Gt(value T) Filter[M] { return f.is("gt", value) }
func (f holding[M, T]) Ge(value T) Filter[M] { return f.is("ge", value) }

// In finds the records whose field is one of these.
func (f holding[M, T]) In(values ...T) Filter[M] {
	return Filter[M]{map[string]any{"field": f.path, "op": "in", "values": list(values)}}
}

// Sort is an order of records.
type Sort[M any] struct {
	field string
	desc  bool
}

func (f FieldOf[M, T]) Asc() Sort[M]  { return Sort[M]{f.path, false} }
func (f FieldOf[M, T]) Desc() Sort[M] { return Sort[M]{f.path, true} }

// Query says which records of M, and what of them.
type Query[M any] struct {
	// All of them hold.
	Where []Filter[M]
	// Words to find in the fields marked @search.
	Search string
	Sort   Sort[M]
	// The fields to return, all without it. The others are empty in the answer.
	// With one of another record, Through a reference, that record comes along.
	Fields []Named[M]
	// References whose records come along.
	Joins []Joining[M]
	// Sets whose members come with each record, by id: 100 of each at most, and
	// Members pages through more. Nil in one the caller may not read.
	Sets []OwnSetOf[M]
	// 50 without it, 1000 at most.
	Limit int
	// The Next of the page before.
	After *Next
	// Also count every record the caller may read.
	Total bool
	// Also say which of these the caller may do with each record, as Check does:
	// "update", "delete", or an action of the app's own.
	Actions []string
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
	// Those of the Actions asked about that the caller may do with each record.
	Allowed map[ID][]string
}

func (q Query[M]) body(model string) map[string]any {
	fields := names(q.Fields)
	for _, field := range fields {
		// The id says whether there is a record, for the caller.
		if ref, _, ok := strings.Cut(field, "."); ok && !slices.Contains(fields, ref+".id") {
			fields = append(fields, ref+".id")
		}
	}
	body := map[string]any{"model": model, "filters": list(q.Where), "joins": names(q.Joins), "fields": fields, "total": q.Total}
	if len(q.Sets) > 0 {
		body["sets"] = names(q.Sets)
	}
	if q.Actions != nil {
		body["actions"] = q.Actions
	}
	if q.After != nil {
		body["after"] = q.After
	}
	return found(body, q.Search, q.Sort.field, q.Sort.desc, q.Limit)
}

func found(body map[string]any, search, sort string, desc bool, limit int) map[string]any {
	if search != "" {
		body["search"] = search
	}
	if sort != "" {
		body["sort"] = map[string]any{"field": sort, "desc": desc}
	}
	if limit != 0 {
		body["limit"] = limit
	}
	return body
}

func names[N interface{ named() string }](fields []N) []string {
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

// Measure is what a summary works out of each group: Sum, Avg, Min or Max.
type Measure[M any] struct{ what, field string }

func Sum[M any](of Holding[M, int64]) Measure[M] { return Measure[M]{"sum", of.named()} }
func Avg[M any](of Holding[M, int64]) Measure[M] { return Measure[M]{"avg", of.named()} }

// Min is the least number, or the first time.
func Min[M any, T int64 | Time](of Holding[M, T]) Measure[M] { return Measure[M]{"min", of.named()} }

// Max is the greatest number, or the last time.
func Max[M any, T int64 | Time](of Holding[M, T]) Measure[M] { return Measure[M]{"max", of.named()} }

// GroupSort is an order of the groups of a summary.
type GroupSort[M any] struct {
	field string
	desc  bool
}

func (m Measure[M]) Asc() GroupSort[M]  { return GroupSort[M]{m.what + "." + m.field, false} }
func (m Measure[M]) Desc() GroupSort[M] { return GroupSort[M]{m.what + "." + m.field, true} }

// ByCount sorts groups by how many records are in each.
func ByCount[M any](desc bool) GroupSort[M] { return GroupSort[M]{"count", desc} }

// ByValue sorts groups by the value they are made of.
func ByValue[M any](of Grouping[M], desc bool) GroupSort[M] { return GroupSort[M]{of.named(), desc} }

// SummaryOf says what of the records of M to count and add up.
type SummaryOf[M any] struct {
	Where  []Filter[M]
	Search string
	// One group for each value of these. One group of all without it.
	By []Grouping[M]
	// How many records there are always comes.
	Of   []Measure[M]
	Sort GroupSort[M]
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

type conn struct {
	to Config
	// Of the job that its calls are for.
	claim string
}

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
func (r reads[R]) List(ctx context.Context, q Query[R]) (PageOf[R], error) {
	var raw struct {
		Items   []json.RawMessage
		Next    *Next
		Total   *int64
		Allowed map[ID][]string
	}
	page := PageOf[R]{}
	if err := r.of.conn.post(ctx, "/app/list", q.body(r.of.model), &raw); err != nil {
		return page, err
	}
	page.Items, page.Next = make([]R, len(raw.Items)), raw.Next
	page.Total, page.Allowed = raw.Total, raw.Allowed
	for i, item := range raw.Items {
		if err := read(item, &page.Items[i]); err != nil {
			return page, err
		}
	}
	return page, nil
}

// All is all of them, one after another, whatever the Limit of a page.
func (r reads[R]) All(ctx context.Context, q Query[R]) iter.Seq2[R, error] {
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
func (r reads[R]) Get(ctx context.Context, id ID, joins ...Joining[R]) (*R, error) {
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
func (r reads[R]) Summary(ctx context.Context, of SummaryOf[R]) ([]SummaryGroup, error) {
	measures := map[string][]string{}
	for _, m := range of.Of {
		measures[m.what] = append(measures[m.what], m.field)
	}
	body := r.of.body(map[string]any{"filters": list(of.Where), "by": names(of.By)})
	for what, fields := range measures {
		body[what] = fields
	}
	var groups struct{ Items []SummaryGroup }
	err := r.of.conn.post(ctx, "/app/summary", found(body, of.Search, of.Sort.field, of.Sort.desc, of.Limit), &groups)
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
func New(config Config) *Atom { return over(&conn{to: config}) }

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
	return over(&conn{to, a.conn.claim})
}

// Write makes several writes, in order: all of them, or none.
func (a *Atom) Write(ctx context.Context, writes []Write, options ...WriteOption) ([]Made, error) {
	var made struct{ Items []Made }
	err := a.conn.once(ctx, "/app/write", map[string]any{"writes": writes}, options, &made)
	return made.Items, err
}

// TakenJob is a job that the app leaves to a server of its own, and that this
// one has.
type TakenJob struct {
	Name string
	// The record it is for.
	ID     ID
	Tenant ID
	// The same each time this job is tried, and another once it is started
	// anew: a name for what must happen once, such as the RetryKey of a write.
	Run string
	// 1 for the first.
	Attempt int
	// Empty for one that nobody started, but the clock.
	StartedBy ID
	// For what the job does: in its tenant, and as part of it. Atom refuses a
	// write once the job is another server's.
	Atom *Atom
}

// WorkOptions says how a server does its jobs.
type WorkOptions struct {
	// How many to do at the same time: 1 without it.
	AtOnce int
	// Told what went wrong, with the job if it was in one. Without it, the log
	// is.
	OnError func(err error, job *TakenJob)
}

func (o WorkOptions) wrong(err error, job *TakenJob) {
	switch {
	case o.OnError != nil:
		o.OnError(err, job)
	case job != nil:
		slog.Error("a job went wrong", "job", job.Name, "id", job.ID, "error", err)
	default:
		slog.Error("no jobs from Atom", "error", err)
	}
}

type gaveUp struct{ error }

func (g gaveUp) Unwrap() error { return g.error }

// GiveUp is what a job returns that is of no use to try again: a person looks
// at it then.
func GiveUp(err error) error { return gaveUp{err} }

// Work does the jobs that the app leaves to a server of its own, as they come.
// Once ctx is done it takes no more, and returns when those under way are
// finished. It returns an error when the caller may not take one.
//
// A job is done once its function returns nil, and tried again after a pause
// when that is an error. It may run again after it did its work, if nobody
// could say so: what it does twice must count once. Its context ends when the
// job is not this server's any more.
func (a *Atom) Work(ctx context.Context, jobs JobHandlers, options WorkOptions) error {
	do := jobs.all()
	wait := 20
	if client := a.conn.to.HTTP; client != nil && client.Timeout > 0 {
		wait = min(wait, int(client.Timeout/(2*time.Second)))
	}
	body := map[string]any{"jobs": slices.Sorted(maps.Keys(do)), "wait": wait}
	if a.conn.to.Tenant != "" {
		body["tenant_id"] = a.conn.to.Tenant
	}
	free := make(chan struct{}, max(1, options.AtOnce))
	var running sync.WaitGroup
	defer running.Wait()
	silent := 0
	for {
		select {
		case free <- struct{}{}:
		case <-ctx.Done():
			return nil
		}
		var got struct {
			Job *struct {
				Job, Run, Claim string
				ID              ID
				Attempt         int
				Tenant          ID `json:"tenant_id"`
				StartedBy       ID `json:"started_by"`
			}
		}
		err := a.conn.call(ctx, "POST", "/app/jobs/take", body, &got, false)
		if err == nil && got.Job != nil {
			silent = 0
			of := got.Job
			to := a.conn.to
			to.Tenant = of.Tenant
			job := &TakenJob{of.Job, of.ID, of.Tenant, of.Run, of.Attempt, of.StartedBy, over(&conn{to, of.Claim})}
			running.Add(1)
			go func() {
				defer running.Done()
				a.do(ctx, job, do[of.Job], options)
				<-free
			}()
			continue
		}
		<-free
		if ctx.Err() != nil {
			return nil
		}
		if err == nil {
			silent = 0
			continue
		}
		no, ok := err.(*Error)
		if !ok || !no.Passing() {
			return err
		}
		options.wrong(err, nil)
		pause := min(30*time.Second, time.Second<<min(silent, 5))
		silent++
		select {
		case <-ctx.Done():
		case <-time.After(max(pause, no.RetryAfter)):
		}
	}
}

func (a *Atom) do(ctx context.Context, job *TakenJob, run func(context.Context, *TakenJob) error, options WorkOptions) {
	// Who takes no more jobs finishes this one.
	ctx = context.WithoutCancel(ctx)
	say := func(what string, body map[string]any) error {
		body["claim"] = job.Atom.conn.claim
		return a.conn.call(ctx, "POST", "/app/jobs/"+what, body, nil, true)
	}
	mine, lost := context.WithCancel(ctx)
	defer lost()
	over := make(chan struct{})
	go func() {
		// It is this server's for a minute and a half at a time.
		for missed := 0; missed < 3; {
			select {
			case <-over:
				return
			case <-time.After(30 * time.Second):
			}
			err := say("keep", map[string]any{})
			if no, ok := err.(*Error); err == nil {
				missed = 0
			} else if ok && no.Passing() {
				missed++
			} else {
				break
			}
		}
		lost()
	}()
	err := run(mine, job)
	close(over)
	if err == nil {
		err = say("done", map[string]any{})
	} else {
		options.wrong(err, job)
		var last gaveUp
		err = say("fail", map[string]any{"error": err.Error(), "again": !errors.As(err, &last)})
	}
	// Another has it, or the answer to the same call before got lost.
	if no, ok := err.(*Error); err != nil && !(ok && no.Status == http.StatusConflict) {
		options.wrong(err, job)
	}
}

// OwnTenant is a tenant that the caller may see.
type OwnTenant struct {
	ID    ID      `json:"id"`
	Name  string  `json:"name"`
	Alias *string `json:"alias"`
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

func execute[T any](ctx context.Context, c *conn, operation string, id ID, input any, options []WriteOption) (T, error) {
	var done struct {
		Result T `json:"result"`
	}
	body := map[string]any{"operation": operation, "id": id, "input": input}
	err := c.once(ctx, "/app/execute", body, options, &done)
	return done.Result, err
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
	if c.claim != "" {
		request.Header.Set("Atom-Job", c.claim)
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
