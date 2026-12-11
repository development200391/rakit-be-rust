use axum::{extract::FromRequestParts, http::request::Parts};

use crate::error::AppError;

pub const DEFAULT_PAGE: u64 = 1;
pub const DEFAULT_LIMIT: u64 = 20;
pub const MAX_LIMIT: u64 = 100;

/// Arah pengurutan kolom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Asc,
    Desc,
}

impl SortDirection {
    pub const fn as_sql(self) -> &'static str {
        match self {
            Self::Asc => "ASC",
            Self::Desc => "DESC",
        }
    }
}

/// Definisi satu kolom urutan dari parameter `sort=-created_at,name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortField {
    pub field: String,
    pub direction: SortDirection,
}

/// Operator filter baku `Rakit Protocol v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilterOp {
    Eq,
    In,
    Gte,
    Lte,
    ILike,
}

impl FilterOp {
    pub fn parse(raw: &str) -> Result<Self, AppError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "eq" => Ok(Self::Eq),
            "in" => Ok(Self::In),
            "gte" => Ok(Self::Gte),
            "lte" => Ok(Self::Lte),
            "ilike" => Ok(Self::ILike),
            other => Err(AppError::BadRequest(format!(
                "Operator filter tidak didukung: '{other}'"
            ))),
        }
    }
}

/// Satu kondisi filter yang diekstrak dari `filter[col]=val` atau `filter[col][op]=val`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterCondition {
    pub field: String,
    pub op: FilterOp,
    pub values: Vec<String>,
}

/// Extractor standar `Rakit Protocol v1` untuk query list (`DataGrid` + `FilterBar`).
///
/// Mendukung:
/// - `page` (default `1`, min `1`)
/// - `limit` (default `20`, max `100`)
/// - `cursor` (opsional untuk keyset/cursor pagination)
/// - `sort=-created_at,name` (`-` = DESC)
/// - `search=kata`
/// - `filter[status]=active` (`eq`)
/// - `filter[status][in]=queued,preparing` (`in`)
/// - `filter[created_at][gte]=2026-12-01` (`gte` / `lte` / `ilike`)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListQuery {
    pub page: u64,
    pub limit: u64,
    pub cursor: Option<String>,
    pub sort: Vec<SortField>,
    pub search: Option<String>,
    pub filters: Vec<FilterCondition>,
}

impl Default for ListQuery {
    fn default() -> Self {
        Self {
            page: DEFAULT_PAGE,
            limit: DEFAULT_LIMIT,
            cursor: None,
            sort: Vec::new(),
            search: None,
            filters: Vec::new(),
        }
    }
}

impl ListQuery {
    /// Menghitung SQL `OFFSET` dari `page` dan `limit`.
    #[inline]
    pub const fn offset(&self) -> u64 {
        self.page.saturating_sub(1).saturating_mul(self.limit)
    }

    /// Parsing query string URL mentah (tanpa leading `?`).
    pub fn from_query_str(query: &str) -> Result<Self, AppError> {
        let mut parsed = Self::default();

        for (raw_key, raw_val) in url::form_urlencoded::parse(query.as_bytes()) {
            let key = raw_key.trim();
            let val = raw_val.trim();

            match key {
                "page" => {
                    if !val.is_empty() {
                        let p = val.parse::<u64>().map_err(|_| {
                            AppError::BadRequest("Parameter 'page' harus angka bulat positif".into())
                        })?;
                        parsed.page = p.max(1);
                    }
                }
                "limit" => {
                    if !val.is_empty() {
                        let l = val.parse::<u64>().map_err(|_| {
                            AppError::BadRequest(
                                "Parameter 'limit' harus angka bulat positif".into(),
                            )
                        })?;
                        parsed.limit = l.clamp(1, MAX_LIMIT);
                    }
                }
                "cursor" => {
                    if !val.is_empty() {
                        parsed.cursor = Some(val.to_string());
                    }
                }
                "search" => {
                    if !val.is_empty() {
                        parsed.search = Some(val.to_string());
                    }
                }
                "sort" => {
                    for part in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        let (direction, field) = if let Some(stripped) = part.strip_prefix('-') {
                            (SortDirection::Desc, stripped.trim())
                        } else if let Some(stripped) = part.strip_prefix('+') {
                            (SortDirection::Asc, stripped.trim())
                        } else {
                            (SortDirection::Asc, part)
                        };
                        if field.is_empty() {
                            return Err(AppError::BadRequest(
                                "Nama kolom pada parameter 'sort' tidak valid".into(),
                            ));
                        }
                        parsed.sort.push(SortField {
                            field: field.to_string(),
                            direction,
                        });
                    }
                }
                _ if key.starts_with("filter[") => {
                    let condition = parse_filter_param(key, val)?;
                    if let Some(cond) = condition {
                        parsed.filters.push(cond);
                    }
                }
                _ => {
                    // Abaikan query param lain yang tidak termasuk protokol list
                }
            }
        }

        Ok(parsed)
    }
}

fn parse_filter_param(key: &str, val: &str) -> Result<Option<FilterCondition>, AppError> {
    let rest = key
        .strip_prefix("filter[")
        .ok_or_else(|| AppError::BadRequest(format!("Format filter tidak valid: '{key}'")))?;

    // Format 1: filter[col]
    // Format 2: filter[col][op]
    let (field, op) = if let Some(col) = rest.strip_suffix(']') {
        if let Some((col_part, op_part)) = col.split_once("][") {
            (col_part.trim(), FilterOp::parse(op_part)?)
        } else {
            (col.trim(), FilterOp::Eq)
        }
    } else {
        return Err(AppError::BadRequest(format!(
            "Format kurung filter tidak valid: '{key}'"
        )));
    };

    if field.is_empty() || field.contains('[') || field.contains(']') {
        return Err(AppError::BadRequest(format!(
            "Nama kolom filter tidak valid: '{key}'"
        )));
    }

    if val.is_empty() {
        return Ok(None);
    }

    let values: Vec<String> = match op {
        FilterOp::In => val
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        _ => vec![val.to_string()],
    };

    if values.is_empty() {
        return Ok(None);
    }

    Ok(Some(FilterCondition {
        field: field.to_string(),
        op,
        values,
    }))
}

impl<S> FromRequestParts<S> for ListQuery
where
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Self::from_query_str(parts.uri.query().unwrap_or(""))
    }
}
