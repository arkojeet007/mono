// SPDX-License-Identifier: MPL-2.0

//! Dynamic pricing catalog fetched from `koru.do/v1/app/pricing`.
//!
//! Keeps desktop onboarding in sync with `/pricing` (tier names, storage
//! allowances, monthly/yearly amounts, Forest TB bounds, and localized labels)
//! without hardcoding plan details in the desktop binary. A built-in fallback
//! is used until the background fetch completes or when the device is offline.

use std::time::Duration;

use serde::Deserialize;

use super::WelcomeBillingInterval;

const MAX_RESPONSE_BYTES: usize = 64 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PricingCatalog {
    pub version: u32,
    pub locale: String,
    pub contact_path: String,
    pub billing: BillingLabels,
    pub free: FreePlanSpec,
    pub paid: PaidPlansSpec,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BillingLabels {
    pub monthly: String,
    pub yearly: String,
    pub save_badge: String,
    pub period_month: String,
    pub period_year: String,
    pub billed_monthly: String,
    pub billed_yearly_estimate: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FreePlanSpec {
    pub name: String,
    pub description: String,
    pub storage_caption: String,
    pub storage_amount: String,
    pub price: String,
    pub billing_note: String,
    pub cta: String,
    pub features: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PaidPlansSpec {
    pub storage_caption: String,
    pub extra_storage_title: String,
    pub extra_storage_rate_monthly: String,
    pub extra_storage_rate_yearly: String,
    pub storage_tb: String,
    pub storage_tb_plus: String,
    pub custom_price_title: String,
    pub custom_price_note: String,
    pub custom_cta: String,
    pub feature_everything_free: String,
    pub feature_storage: String,
    pub feature_no_checkins: String,
    pub tiers: Vec<PaidTierSpec>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PaidTierSpec {
    pub id: String,
    pub name: String,
    pub description: String,
    pub storage_label: String,
    pub storage_bytes: u64,
    pub cta: String,
    pub monthly_plan: String,
    pub yearly_plan: String,
    pub monthly_cents: u64,
    pub yearly_cents: u64,
    pub monthly_available: bool,
    pub yearly_available: bool,
    #[serde(default)]
    pub graduated: Option<GraduatedSpec>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GraduatedSpec {
    pub min_tb: u32,
    pub max_tb: u32,
    pub monthly_extra_tb_cents: u64,
    pub yearly_extra_tb_cents: u64,
}

/// Computed display values for the currently selected paid tier, interval, and
/// (for Forest) TB count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PaidSelectionView {
    pub tier_name: String,
    pub description: String,
    pub storage_label: String,
    pub plan_code: String,
    pub quantity: u32,
    pub is_custom: bool,
    pub price: String,
    pub period: String,
    pub billing_note: String,
    pub cta_label: String,
    pub extra_rate_text: Option<String>,
    pub feature_storage: String,
    pub summary_note: String,
}

pub(crate) fn site_origin(configured_support_url: Option<&str>) -> String {
    const DEFAULT_ORIGIN: &str = "https://www.koru.do";
    configured_support_url
        .and_then(|raw| {
            let raw = raw.trim();
            let (scheme, rest) = raw.split_once("://")?;
            if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
                return None;
            }
            let host = rest.split(['/', '?', '#']).next()?;
            (!host.is_empty()).then(|| format!("{}://{host}", scheme.to_ascii_lowercase()))
        })
        .unwrap_or_else(|| DEFAULT_ORIGIN.to_owned())
}

pub(crate) fn locale_segment(lang: koru_i18n::Lang) -> &'static str {
    match lang {
        koru_i18n::Lang::En => "en",
        koru_i18n::Lang::Es => "es",
        koru_i18n::Lang::PtBr => "pt",
        koru_i18n::Lang::De => "de",
        koru_i18n::Lang::Fr => "fr",
        koru_i18n::Lang::Ar => "ar",
        koru_i18n::Lang::ZhHans => "zh",
        koru_i18n::Lang::Ja => "ja",
    }
}

pub(crate) fn pricing_api_url(
    configured_support_url: Option<&str>,
    lang: koru_i18n::Lang,
) -> String {
    let origin = site_origin(configured_support_url);
    let segment = locale_segment(lang);
    format!("{origin}/v1/app/pricing?locale={segment}")
}

pub(crate) fn format_usd_cents(cents: u64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

pub(crate) fn format_usd_whole_or_cents(cents: u64) -> String {
    if cents.is_multiple_of(100) {
        format!("${}", cents / 100)
    } else {
        format_usd_cents(cents)
    }
}

fn interpolate(template: &str, replacements: &[(&str, &str)]) -> String {
    let mut out = template.to_owned();
    for (key, value) in replacements {
        let token = format!("{{{key}}}");
        out = out.replace(&token, value);
    }
    out
}

impl PricingCatalog {
    /// Offline fallback mirroring `/pricing` until the live `/v1/app/pricing`
    /// fetch returns.
    pub(crate) fn fallback(lang: koru_i18n::Lang) -> Self {
        let segment = locale_segment(lang);
        Self {
            version: 1,
            locale: segment.to_owned(),
            contact_path: format!("/{segment}/contact"),
            billing: BillingLabels {
                monthly: "Monthly".into(),
                yearly: "Yearly".into(),
                save_badge: "Save 15%".into(),
                period_month: "/ month".into(),
                period_year: "/ year".into(),
                billed_monthly: "Billed monthly".into(),
                billed_yearly_estimate: "~{estimate}/month · Billed yearly".into(),
            },
            free: FreePlanSpec {
                name: "Free".into(),
                description: "Everything you need to work across your devices.".into(),
                storage_caption: "Cloud file storage".into(),
                storage_amount: "1 GB".into(),
                price: "$0".into(),
                billing_note: "No subscription needed".into(),
                cta: "Get started for free".into(),
                features: vec![
                    "Unlimited notes".into(),
                    "Cloud sync".into(),
                    "Peer-to-peer sync".into(),
                    "Koru in your AI assistants, up to 500 actions a day".into(),
                    "Assistants on your own computer: unlimited".into(),
                    "Offline access".into(),
                    "Bring your own AI".into(),
                ],
            },
            paid: PaidPlansSpec {
                storage_caption: "Choose your cloud file storage".into(),
                extra_storage_title: "Need more storage?".into(),
                extra_storage_rate_monthly: "{price}/month per extra TB".into(),
                extra_storage_rate_yearly: "{price}/year per extra TB (~{estimate}/mo)".into(),
                storage_tb: "{tb} TB".into(),
                storage_tb_plus: "{tb}+ TB".into(),
                custom_price_title: "Contact us".into(),
                custom_price_note: "Custom pricing for teams and large archives".into(),
                custom_cta: "Contact us".into(),
                feature_everything_free: "Everything in Free".into(),
                feature_storage: "{storage} cloud file storage".into(),
                feature_no_checkins: "No periodic feedback check-ins".into(),
                tiers: vec![
                    PaidTierSpec {
                        id: "pro".into(),
                        name: "Sprout".into(),
                        description: "More space for your everyday work.".into(),
                        storage_label: "5 GB".into(),
                        storage_bytes: 5_000_000_000,
                        cta: "Get Sprout".into(),
                        monthly_plan: "pro".into(),
                        yearly_plan: "pro_yearly".into(),
                        monthly_cents: 499,
                        yearly_cents: 5090,
                        monthly_available: true,
                        yearly_available: true,
                        graduated: None,
                    },
                    PaidTierSpec {
                        id: "pro_plus".into(),
                        name: "Grove".into(),
                        description: "Room for years of documents, PDFs, and projects.".into(),
                        storage_label: "100 GB".into(),
                        storage_bytes: 100_000_000_000,
                        cta: "Get Grove".into(),
                        monthly_plan: "s1".into(),
                        yearly_plan: "y1".into(),
                        monthly_cents: 999,
                        yearly_cents: 9999,
                        monthly_available: true,
                        yearly_available: true,
                        graduated: None,
                    },
                    PaidTierSpec {
                        id: "max".into(),
                        name: "Forest".into(),
                        description: "Space for your entire archive, media, and research.".into(),
                        storage_label: "1 TB".into(),
                        storage_bytes: 1_000_000_000_000,
                        cta: "Get Forest".into(),
                        monthly_plan: "max".into(),
                        yearly_plan: "max_yearly".into(),
                        monthly_cents: 2999,
                        yearly_cents: 30590,
                        monthly_available: true,
                        yearly_available: true,
                        graduated: Some(GraduatedSpec {
                            min_tb: 1,
                            max_tb: 10,
                            monthly_extra_tb_cents: 2500,
                            yearly_extra_tb_cents: 25500,
                        }),
                    },
                ],
            },
        }
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.version == 1
            && !self.paid.tiers.is_empty()
            && self
                .paid
                .tiers
                .iter()
                .all(|t| !t.name.is_empty() && !t.storage_label.is_empty())
    }

    pub(crate) fn contact_url(&self, configured_support_url: Option<&str>) -> String {
        let origin = site_origin(configured_support_url);
        let path = if self.contact_path.starts_with('/') {
            self.contact_path.as_str()
        } else {
            "/en/contact"
        };
        format!("{origin}{path}")
    }

    pub(crate) fn free_summary_note(&self) -> String {
        let storage = interpolate(
            &self.paid.feature_storage,
            &[("storage", self.free.storage_amount.as_str())],
        );
        format!("{storage} · {}", self.free.price)
    }

    pub(crate) fn paid_selection(
        &self,
        tier_index: usize,
        interval: WelcomeBillingInterval,
        max_tb: u32,
    ) -> PaidSelectionView {
        let tier = self
            .paid
            .tiers
            .get(tier_index)
            .or_else(|| self.paid.tiers.first())
            .expect("pricing catalog always has at least one paid tier");
        let is_yearly = interval == WelcomeBillingInterval::Yearly;

        let (storage_label, is_custom, quantity, total_cents, extra_rate_text) =
            if let Some(grad) = tier.graduated {
                let custom = max_tb > grad.max_tb;
                let tb = max_tb.clamp(grad.min_tb, grad.max_tb);
                let extra = u64::from(tb.saturating_sub(grad.min_tb));
                let label = if custom {
                    let max_s = grad.max_tb.to_string();
                    interpolate(&self.paid.storage_tb_plus, &[("tb", max_s.as_str())])
                } else {
                    let tb_s = tb.to_string();
                    interpolate(&self.paid.storage_tb, &[("tb", tb_s.as_str())])
                };
                let cents = if is_yearly {
                    tier.yearly_cents + extra * grad.yearly_extra_tb_cents
                } else {
                    tier.monthly_cents + extra * grad.monthly_extra_tb_cents
                };
                let extra_text = if is_yearly {
                    let price_s = format_usd_whole_or_cents(grad.yearly_extra_tb_cents);
                    let est_s = format_usd_cents((grad.yearly_extra_tb_cents + 6) / 12);
                    interpolate(
                        &self.paid.extra_storage_rate_yearly,
                        &[("price", price_s.as_str()), ("estimate", est_s.as_str())],
                    )
                } else {
                    let price_s = format_usd_whole_or_cents(grad.monthly_extra_tb_cents);
                    interpolate(
                        &self.paid.extra_storage_rate_monthly,
                        &[("price", price_s.as_str())],
                    )
                };
                (label, custom, tb, cents, Some(extra_text))
            } else {
                let cents = if is_yearly {
                    tier.yearly_cents
                } else {
                    tier.monthly_cents
                };
                (tier.storage_label.clone(), false, 1, cents, None)
            };

        let feature_storage = interpolate(
            &self.paid.feature_storage,
            &[("storage", storage_label.as_str())],
        );

        if is_custom {
            return PaidSelectionView {
                tier_name: tier.name.clone(),
                description: tier.description.clone(),
                storage_label,
                plan_code: if is_yearly {
                    tier.yearly_plan.clone()
                } else {
                    tier.monthly_plan.clone()
                },
                quantity,
                is_custom: true,
                price: self.paid.custom_price_title.clone(),
                period: String::new(),
                billing_note: self.paid.custom_price_note.clone(),
                cta_label: self.paid.custom_cta.clone(),
                extra_rate_text,
                feature_storage,
                summary_note: self.paid.custom_price_note.clone(),
            };
        }

        let price = format_usd_cents(total_cents);
        let period = if is_yearly {
            self.billing.period_year.clone()
        } else {
            self.billing.period_month.clone()
        };
        let billing_note = if is_yearly {
            let est = format_usd_cents((total_cents + 6) / 12);
            interpolate(
                &self.billing.billed_yearly_estimate,
                &[("estimate", est.as_str())],
            )
        } else {
            self.billing.billed_monthly.clone()
        };
        let summary_note = format!("{feature_storage} · {price} {period}");

        PaidSelectionView {
            tier_name: tier.name.clone(),
            description: tier.description.clone(),
            storage_label,
            plan_code: if is_yearly {
                tier.yearly_plan.clone()
            } else {
                tier.monthly_plan.clone()
            },
            quantity,
            is_custom: false,
            price,
            period,
            billing_note,
            cta_label: tier.cta.clone(),
            extra_rate_text,
            feature_storage,
            summary_note,
        }
    }
}

/// Fetch the live pricing catalog from `koru.do/v1/app/pricing`. Runs on a
/// background thread; failures return `None` so the modal keeps its fallback.
pub(crate) fn fetch_pricing_catalog(
    configured_support_url: Option<&str>,
    lang: koru_i18n::Lang,
) -> Option<PricingCatalog> {
    let url = pricing_api_url(configured_support_url, lang);
    let client = reqwest::blocking::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::limited(3))
        .build()
        .ok()?;
    let response = client
        .get(&url)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let bytes = response.bytes().ok()?;
    if bytes.len() > MAX_RESPONSE_BYTES {
        return None;
    }
    let catalog: PricingCatalog = serde_json::from_slice(&bytes).ok()?;
    catalog.is_valid().then_some(catalog)
}
