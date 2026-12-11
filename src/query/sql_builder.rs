use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate, Utc};
use sqlx::{Postgres, QueryBuilder};
use uuid::Uuid;

use crate::error::AppError;
use crate::query::list_query::{FilterOp, ListQuery};

/// Tipe kolom database untuk parsing dan bind parameter yang aman terhadap tipe data PostgreSQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    Text,
    Int,
    Bool,
    Uuid,
    Timestamp,
}

/// Spesifikasi satu kolom yang diizinkan untuk difilter.
#[derive(Debug, Clone)]
pub struct FilterFieldSpec {
    pub sql_column: &'static str,
    pub field_type: FieldType,
    pub allowed_ops: HashSet<FilterOp>,
}

/// Whitelist kolom sort, filter, dan search agar query dinamis `sqlx::QueryBuilder`
/// 100% bebas SQL Injection.
#[derive(Debug, Clone, Default)]
pub struct QuerySpec {
    filters: HashMap<&'static str, FilterFieldSpec>,
    sorts: HashMap<&'static str, &'static str>,
    search_columns: Vec<&'static str>,
}

impl QuerySpec {
    pub fn new() -> Self {
        Self::default()
    }

    /// Mendaftarkan kolom filter beserta nama kolom SQL, tipe data, dan operator yang diizinkan.
    pub fn allow_filter(
        mut self,
        public_name: &'static str,
        sql_column: &'static str,
        field_type: FieldType,
        allowed_ops: &[FilterOp],
    ) -> Self {
        self.filters.insert(
            public_name,
            FilterFieldSpec {
                sql_column,
                field_type,
                allowed_ops: allowed_ops.iter().copied().collect(),
            },
        );
        self
    }

    /// Mendaftarkan kolom yang boleh dipakai pada parameter `sort`.
    pub fn allow_sort(mut self, public_name: &'static str, sql_column: &'static str) -> Self {
        self.sorts.insert(public_name, sql_column);
        self
    }

    /// Mendaftarkan kolom teks yang dicari saat parameter `search` diisi (`ILIKE`).
    pub fn allow_search(mut self, sql_columns: &[&'static str]) -> Self {
        self.search_columns.extend_from_slice(sql_columns);
        self
    }

    /// Menerapkan klausa `WHERE` / `AND` untuk `search` dan `filters` ke `sqlx::QueryBuilder`.
    /// Set `has_where = true` jika query sebelumnya sudah memiliki `WHERE` (misal `WHERE tenant_id = $1`).
    pub fn apply_where<'args>(
        &self,
        qb: &mut QueryBuilder<'args, Postgres>,
        query: &ListQuery,
        mut has_where: bool,
    ) -> Result<bool, AppError> {
        if let Some(search) = &query.search {
            if !self.search_columns.is_empty() {
                push_conjunction(qb, &mut has_where);
                let pattern = format!("%{}%", escape_like(search));
                qb.push("(");
                for (idx, col) in self.search_columns.iter().enumerate() {
                    if idx > 0 {
                        qb.push(" OR ");
                    }
                    qb.push(*col);
                    qb.push(" ILIKE ");
                    qb.push_bind(pattern.clone());
                    qb.push(" ESCAPE '\\'");
                }
                qb.push(")");
            }
        }

        for cond in &query.filters {
            let spec = self.filters.get(cond.field.as_str()).ok_or_else(|| {
                AppError::BadRequest(format!("Kolom filter tidak diizinkan: '{}'", cond.field))
            })?;

            if !spec.allowed_ops.contains(&cond.op) {
                return Err(AppError::BadRequest(format!(
                    "Operator filter tidak diizinkan untuk kolom '{}'",
                    cond.field
                )));
            }

            push_conjunction(qb, &mut has_where);

            match cond.op {
                FilterOp::Eq => {
                    qb.push(spec.sql_column).push(" = ");
                    push_typed_bind(qb, spec.field_type, &cond.values[0], &cond.field)?;
                }
                FilterOp::Gte => {
                    qb.push(spec.sql_column).push(" >= ");
                    push_typed_bind(qb, spec.field_type, &cond.values[0], &cond.field)?;
                }
                FilterOp::Lte => {
                    qb.push(spec.sql_column).push(" <= ");
                    push_typed_bind(qb, spec.field_type, &cond.values[0], &cond.field)?;
                }
                FilterOp::ILike => {
                    if spec.field_type != FieldType::Text {
                        return Err(AppError::BadRequest(format!(
                            "Operator 'ilike' hanya untuk kolom teks: '{}'",
                            cond.field
                        )));
                    }
                    let pattern = format!("%{}%", escape_like(&cond.values[0]));
                    qb.push(spec.sql_column)
                        .push(" ILIKE ")
                        .push_bind(pattern)
                        .push(" ESCAPE '\\'");
                }
                FilterOp::In => {
                    qb.push(spec.sql_column).push(" IN (");
                    let mut separated = qb.separated(", ");
                    for raw_val in &cond.values {
                        push_typed_separated(&mut separated, spec.field_type, raw_val, &cond.field)?;
                    }
                    separated.push_unseparated(")");
                }
            }
        }

        Ok(has_where)
    }

    /// Menerapkan klausa `ORDER BY` yang ter-whitelist; memakai `default_order_by` jika `query.sort` kosong.
    pub fn apply_sort<'args>(
        &self,
        qb: &mut QueryBuilder<'args, Postgres>,
        query: &ListQuery,
        default_order_by: &'static str,
    ) -> Result<(), AppError> {
        if query.sort.is_empty() {
            if !default_order_by.is_empty() {
                qb.push(" ORDER BY ").push(default_order_by);
            }
            return Ok(());
        }

        qb.push(" ORDER BY ");
        for (idx, sf) in query.sort.iter().enumerate() {
            let sql_col = self.sorts.get(sf.field.as_str()).ok_or_else(|| {
                AppError::BadRequest(format!("Kolom sort tidak diizinkan: '{}'", sf.field))
            })?;
            if idx > 0 {
                qb.push(", ");
            }
            qb.push(*sql_col).push(" ").push(sf.direction.as_sql());
        }
        Ok(())
    }
}

/// Menambahkan `LIMIT $x OFFSET $y` untuk offset pagination.
pub fn apply_offset_pagination<'args>(qb: &mut QueryBuilder<'args, Postgres>, query: &ListQuery) {
    qb.push(" LIMIT ")
        .push_bind(query.limit as i64)
        .push(" OFFSET ")
        .push_bind(query.offset() as i64);
}

/// Helper keyset/cursor pagination berbasis kolom UUIDv7 secara menurun (`id < $cursor ORDER BY id DESC LIMIT $n`).
/// Sangat cepat untuk tabel transaksi besar (ratusan ribu baris) dibanding `OFFSET`.
pub fn apply_keyset_cursor_desc<'args>(
    qb: &mut QueryBuilder<'args, Postgres>,
    id_sql_column: &'static str,
    cursor: Option<&str>,
    has_where: &mut bool,
) -> Result<(), AppError> {
    if let Some(raw_cursor) = cursor {
        let uuid = Uuid::parse_str(raw_cursor)
            .map_err(|_| AppError::BadRequest("Format 'cursor' UUID tidak valid".into()))?;
        push_conjunction(qb, has_where);
        qb.push(id_sql_column).push(" < ").push_bind(uuid);
    }
    Ok(())
}

fn push_conjunction<'args>(qb: &mut QueryBuilder<'args, Postgres>, has_where: &mut bool) {
    if *has_where {
        qb.push(" AND ");
    } else {
        qb.push(" WHERE ");
        *has_where = true;
    }
}

fn escape_like(input: &str) -> String {
    input
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn parse_timestamp(raw: &str, field: &str) -> Result<DateTime<Utc>, AppError> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Ok(dt.with_timezone(&Utc));
    }
    if let Ok(date) = NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        if let Some(ndt) = date.and_hms_opt(0, 0, 0) {
            return Ok(DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc));
        }
    }
    Err(AppError::BadRequest(format!(
        "Format tanggal/waktu tidak valid pada filter '{field}' (gunakan RFC3339 atau YYYY-MM-DD)"
    )))
}

fn push_typed_bind<'args>(
    qb: &mut QueryBuilder<'args, Postgres>,
    field_type: FieldType,
    raw: &str,
    field: &str,
) -> Result<(), AppError> {
    match field_type {
        FieldType::Text => {
            qb.push_bind(raw.to_string());
        }
        FieldType::Int => {
            let v = raw
                .parse::<i64>()
                .map_err(|_| AppError::BadRequest(format!("Filter '{field}' harus angka bulat")))?;
            qb.push_bind(v);
        }
        FieldType::Bool => {
            let v = raw.parse::<bool>().map_err(|_| {
                AppError::BadRequest(format!("Filter '{field}' harus true atau false"))
            })?;
            qb.push_bind(v);
        }
        FieldType::Uuid => {
            let v = Uuid::parse_str(raw)
                .map_err(|_| AppError::BadRequest(format!("Filter '{field}' harus UUID valid")))?;
            qb.push_bind(v);
        }
        FieldType::Timestamp => {
            let v = parse_timestamp(raw, field)?;
            qb.push_bind(v);
        }
    }
    Ok(())
}

fn push_typed_separated<'qb, 'args>(
    sep: &mut sqlx::query_builder::Separated<'qb, 'args, Postgres, &'static str>,
    field_type: FieldType,
    raw: &str,
    field: &str,
) -> Result<(), AppError> {
    match field_type {
        FieldType::Text => {
            sep.push_bind(raw.to_string());
        }
        FieldType::Int => {
            let v = raw
                .parse::<i64>()
                .map_err(|_| AppError::BadRequest(format!("Filter '{field}' harus angka bulat")))?;
            sep.push_bind(v);
        }
        FieldType::Bool => {
            let v = raw.parse::<bool>().map_err(|_| {
                AppError::BadRequest(format!("Filter '{field}' harus true atau false"))
            })?;
            sep.push_bind(v);
        }
        FieldType::Uuid => {
            let v = Uuid::parse_str(raw)
                .map_err(|_| AppError::BadRequest(format!("Filter '{field}' harus UUID valid")))?;
            sep.push_bind(v);
        }
        FieldType::Timestamp => {
            let v = parse_timestamp(raw, field)?;
            sep.push_bind(v);
        }
    }
    Ok(())
}
