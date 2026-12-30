//! Native result codecs shared by domain adapters.
use uuid::Uuid;

/// A `uuid[]` result column. PostgreSQL returns a native array; SQLite returns
/// a JSON array of UUID strings from its native aggregation query.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UuidList(pub Vec<Uuid>);

impl sqlx::Type<sqlx::Postgres> for UuidList {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        <Vec<Uuid> as sqlx::Type<sqlx::Postgres>>::type_info()
    }
    fn compatible(ty: &sqlx::postgres::PgTypeInfo) -> bool {
        <Vec<Uuid> as sqlx::Type<sqlx::Postgres>>::compatible(ty)
    }
}
impl<'r> sqlx::Decode<'r, sqlx::Postgres> for UuidList {
    fn decode(value: sqlx::postgres::PgValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        Ok(Self(<Vec<Uuid> as sqlx::Decode<sqlx::Postgres>>::decode(
            value,
        )?))
    }
}
impl sqlx::Type<sqlx::Sqlite> for UuidList {
    fn type_info() -> sqlx::sqlite::SqliteTypeInfo {
        <str as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
    fn compatible(ty: &sqlx::sqlite::SqliteTypeInfo) -> bool {
        <str as sqlx::Type<sqlx::Sqlite>>::compatible(ty)
    }
}
impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for UuidList {
    fn decode(value: sqlx::sqlite::SqliteValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        let text = <&str as sqlx::Decode<sqlx::Sqlite>>::decode(value)?;
        let items: Vec<String> = serde_json::from_str(text)?;
        items
            .iter()
            .map(|s| Uuid::parse_str(s).map_err(Into::into))
            .collect::<Result<Vec<_>, sqlx::error::BoxDynError>>()
            .map(Self)
    }
}
impl std::ops::Deref for UuidList {
    type Target = Vec<Uuid>;
    fn deref(&self) -> &Vec<Uuid> {
        &self.0
    }
}
impl From<UuidList> for Vec<Uuid> {
    fn from(list: UuidList) -> Self {
        list.0
    }
}

/// A `text[]` result column, with the same two encodings as [`UuidList`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextList(pub Vec<String>);

impl sqlx::Type<sqlx::Postgres> for TextList {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        <Vec<String> as sqlx::Type<sqlx::Postgres>>::type_info()
    }
    fn compatible(ty: &sqlx::postgres::PgTypeInfo) -> bool {
        <Vec<String> as sqlx::Type<sqlx::Postgres>>::compatible(ty)
    }
}
impl<'r> sqlx::Decode<'r, sqlx::Postgres> for TextList {
    fn decode(value: sqlx::postgres::PgValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        Ok(Self(<Vec<String> as sqlx::Decode<sqlx::Postgres>>::decode(
            value,
        )?))
    }
}
impl sqlx::Type<sqlx::Sqlite> for TextList {
    fn type_info() -> sqlx::sqlite::SqliteTypeInfo {
        <str as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
    fn compatible(ty: &sqlx::sqlite::SqliteTypeInfo) -> bool {
        <str as sqlx::Type<sqlx::Sqlite>>::compatible(ty)
    }
}
impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for TextList {
    fn decode(value: sqlx::sqlite::SqliteValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        let text = <&str as sqlx::Decode<sqlx::Sqlite>>::decode(value)?;
        Ok(Self(serde_json::from_str(text)?))
    }
}
impl std::ops::Deref for TextList {
    type Target = Vec<String>;
    fn deref(&self) -> &Vec<String> {
        &self.0
    }
}
impl From<TextList> for Vec<String> {
    fn from(list: TextList) -> Self {
        list.0
    }
}

/// A `text[]` result column of names, each decoded into a `T` (an enum that
/// serializes as its name). Use it as `#[sqlx(try_from = "TextListOf<T>")]`
/// on a `Vec<T>` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextListOf<T>(pub Vec<T>);

impl<T> TextListOf<T>
where
    T: serde::de::DeserializeOwned,
{
    fn parse(list: TextList) -> Result<Self, sqlx::error::BoxDynError> {
        let values = list
            .0
            .into_iter()
            .map(|name| serde_json::from_value(serde_json::Value::String(name)))
            .collect::<Result<_, _>>()?;
        Ok(Self(values))
    }
}
impl<T> sqlx::Type<sqlx::Postgres> for TextListOf<T> {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        <TextList as sqlx::Type<sqlx::Postgres>>::type_info()
    }
    fn compatible(ty: &sqlx::postgres::PgTypeInfo) -> bool {
        <TextList as sqlx::Type<sqlx::Postgres>>::compatible(ty)
    }
}
impl<'r, T: serde::de::DeserializeOwned> sqlx::Decode<'r, sqlx::Postgres> for TextListOf<T> {
    fn decode(value: sqlx::postgres::PgValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        Self::parse(<TextList as sqlx::Decode<sqlx::Postgres>>::decode(value)?)
    }
}
impl<T> sqlx::Type<sqlx::Sqlite> for TextListOf<T> {
    fn type_info() -> sqlx::sqlite::SqliteTypeInfo {
        <TextList as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
    fn compatible(ty: &sqlx::sqlite::SqliteTypeInfo) -> bool {
        <TextList as sqlx::Type<sqlx::Sqlite>>::compatible(ty)
    }
}
impl<'r, T: serde::de::DeserializeOwned> sqlx::Decode<'r, sqlx::Sqlite> for TextListOf<T> {
    fn decode(value: sqlx::sqlite::SqliteValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        Self::parse(<TextList as sqlx::Decode<sqlx::Sqlite>>::decode(value)?)
    }
}
impl<T> From<TextListOf<T>> for Vec<T> {
    fn from(list: TextListOf<T>) -> Self {
        list.0
    }
}

/// A moment as a query's parameter, for a query written once for both
/// databases: a timestamp in PostgreSQL, [`sqlite_timestamp`] in SQLite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct At(pub chrono::DateTime<chrono::Utc>);

impl sqlx::Type<sqlx::Postgres> for At {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        <chrono::DateTime<chrono::Utc> as sqlx::Type<sqlx::Postgres>>::type_info()
    }
}
impl sqlx::Encode<'_, sqlx::Postgres> for At {
    fn encode_by_ref(
        &self,
        buf: &mut sqlx::postgres::PgArgumentBuffer,
    ) -> Result<sqlx::encode::IsNull, sqlx::error::BoxDynError> {
        <chrono::DateTime<chrono::Utc> as sqlx::Encode<sqlx::Postgres>>::encode_by_ref(&self.0, buf)
    }
}
impl sqlx::Type<sqlx::Sqlite> for At {
    fn type_info() -> sqlx::sqlite::SqliteTypeInfo {
        <String as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
}
impl<'q> sqlx::Encode<'q, sqlx::Sqlite> for At {
    fn encode_by_ref(
        &self,
        buf: &mut Vec<sqlx::sqlite::SqliteArgumentValue<'q>>,
    ) -> Result<sqlx::encode::IsNull, sqlx::error::BoxDynError> {
        <String as sqlx::Encode<sqlx::Sqlite>>::encode(sqlite_timestamp(&self.0), buf)
    }
}

/// Fixed-width UTC RFC 3339 timestamp for SQLite text comparisons.
pub fn sqlite_timestamp(value: &chrono::DateTime<chrono::Utc>) -> String {
    value.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}
