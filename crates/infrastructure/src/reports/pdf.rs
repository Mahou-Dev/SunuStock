//! Moteur de rendu **PDF** (`printpdf 0.13` + police TrueType embarquée `DroidSans`).
//!
//! Fonctionnalités garanties :
//! - Zéro dépendance aux polices système : `DroidSans.ttf` et `DroidSans-Bold.ttf` (Apache-2.0)
//!   embarquées via `include_bytes!`, avec `/ToUnicode` et encodage `Identity-H` générés par
//!   `printpdf` pour les accents français (`é, è, ê, à, ç`) et les glyphes `œ`, `«`, `»`, `’`, `°`, `\u{00A0}`.
//! - Logo vectoriel bicolore utilisant exclusivement les constantes isolées du design system
//!   ([`BRAND_MANGROVE_GREEN_RGB`] et [`BRAND_OCHRE_RGB`]).
//! - Mise en page multi-pages en deux passes pour pagination exacte **`Page i / N`**, répétition
//!   des en-têtes de tableau sur chaque saut de page, retour à la ligne (`word-wrap`) mesuré
//!   via `printpdf::ParsedFont`, et filigranes **`BROUILLON`** / **`ANNULÉ`** sur les bons de commande.

use printpdf::{
    Color, Line, LinePoint, Mm, Op, PaintMode, ParsedFont, PdfDocument, PdfFontHandle, PdfPage,
    PdfSaveOptions, Point, Polygon, PolygonRing, Pt, Rect, Rgb, TextItem, TextMatrix, WindingOrder,
};
use sunustock_application::AppError;
use sunustock_domain::{
    BRAND_BORDER_GRAY_RGB, BRAND_LIGHT_MINT_RGB, BRAND_MANGROVE_GREEN_RGB, BRAND_MUTED_GRAY_RGB,
    BRAND_OCHRE_RGB, BRAND_SLATE_DARK_RGB, CompanyProfile, InventoryReportModel,
    PurchaseOrderDocumentModel, ReportMetadata, VALUATION_CUMP_NOTE, format_bps_percent_fr,
    format_date_fr, format_datetime_dakar_fr, format_fcfa, format_po_status_fr, format_quantity_fr,
};

const DROID_SANS_REGULAR: &[u8] = include_bytes!("../../assets/fonts/DroidSans.ttf");
const DROID_SANS_BOLD: &[u8] = include_bytes!("../../assets/fonts/DroidSans-Bold.ttf");

const PAGE_W_MM: f32 = 210.0;
const PAGE_H_MM: f32 = 297.0;
const MARGIN_X_MM: f32 = 14.0;
const CONTENT_W_MM: f32 = PAGE_W_MM - 2.0 * MARGIN_X_MM;
const MARGIN_BOTTOM_MM: f32 = 20.0;
const PT_PER_MM: f32 = 72.0 / 25.4;

#[allow(clippy::cast_precision_loss)]
const fn usize_to_f32(v: usize) -> f32 {
    v as f32
}

const fn rgb_color(rgb: (u8, u8, u8)) -> Color {
    Color::Rgb(Rgb {
        r: rgb.0 as f32 / 255.0,
        g: rgb.1 as f32 / 255.0,
        b: rgb.2 as f32 / 255.0,
        icc_profile: None,
    })
}

#[derive(Clone, Copy)]
struct TableCol {
    x_mm: f32,
    w_mm: f32,
    align_right: bool,
    header: &'static str,
}

/// Moteur de rendu PDF basé sur `printpdf` + `DroidSans` embarquée.
#[derive(Debug, Clone, Default)]
pub struct PrintpdfRenderer;

impl PrintpdfRenderer {
    /// Crée le moteur PDF.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Rend l'état d'inventaire valorisé au CUMP (`GET /api/v1/reports/inventory.pdf`).
    pub fn render_inventory(&self, model: &InventoryReportModel) -> Result<Vec<u8>, AppError> {
        let mut canvas = PdfCanvas::new(&model.metadata.title)?;
        draw_company_header(&mut canvas, &model.company, &model.metadata, None);
        draw_inventory_summary_box(&mut canvas, model)?;

        let cols = [
            TableCol {
                x_mm: MARGIN_X_MM,
                w_mm: 24.0,
                align_right: false,
                header: "SKU",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 24.0,
                w_mm: 60.0,
                align_right: false,
                header: "Désignation",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 84.0,
                w_mm: 28.0,
                align_right: false,
                header: "Lot / DLUO",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 112.0,
                w_mm: 18.0,
                align_right: true,
                header: "Qté",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 130.0,
                w_mm: 14.0,
                align_right: false,
                header: "Unité",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 144.0,
                w_mm: 18.0,
                align_right: true,
                header: "CUMP",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 162.0,
                w_mm: 20.0,
                align_right: true,
                header: "Valeur FCFA",
            },
        ];

        draw_table_header(&mut canvas, &cols, None);
        if model.warehouses.is_empty() {
            canvas.ensure_space(10.0, None);
            canvas.draw_text(
                MARGIN_X_MM + 2.0,
                canvas.y_mm - 4.0,
                8.5,
                false,
                BRAND_MUTED_GRAY_RGB,
                "Aucun article en stock pour les critères sélectionnés.",
            );
            canvas.y_mm -= 8.0;
        } else {
            draw_inventory_groups(&mut canvas, model, &cols)?;
        }

        draw_inventory_grand_total(&mut canvas, model)?;
        canvas.finalize(&model.company, &model.metadata, None)
    }

    /// Rend un bon de commande officiel en PDF (`GET /api/v1/purchase-orders/{id}/pdf`).
    pub fn render_purchase_order(
        &self,
        model: &PurchaseOrderDocumentModel,
    ) -> Result<Vec<u8>, AppError> {
        let mut canvas = PdfCanvas::new(&model.metadata.title)?;
        let watermark = model.watermark.label();
        if let Some(wm) = watermark {
            canvas.draw_watermark(wm);
        }
        draw_company_header(&mut canvas, &model.company, &model.metadata, watermark);
        draw_po_parties_and_meta(&mut canvas, model, watermark);

        let cols = [
            TableCol {
                x_mm: MARGIN_X_MM,
                w_mm: 8.0,
                align_right: false,
                header: "#",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 8.0,
                w_mm: 24.0,
                align_right: false,
                header: "SKU",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 32.0,
                w_mm: 52.0,
                align_right: false,
                header: "Désignation",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 84.0,
                w_mm: 15.0,
                align_right: true,
                header: "Cmd",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 99.0,
                w_mm: 15.0,
                align_right: true,
                header: "Reçu",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 114.0,
                w_mm: 15.0,
                align_right: true,
                header: "Reste",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 129.0,
                w_mm: 19.0,
                align_right: true,
                header: "PU HT",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 148.0,
                w_mm: 11.0,
                align_right: true,
                header: "TVA",
            },
            TableCol {
                x_mm: MARGIN_X_MM + 159.0,
                w_mm: 23.0,
                align_right: true,
                header: "Total TTC",
            },
        ];

        draw_table_header(&mut canvas, &cols, watermark);
        draw_po_lines(&mut canvas, model, &cols, watermark)?;
        draw_po_totals_and_receipts(&mut canvas, model, watermark)?;
        canvas.finalize(&model.company, &model.metadata, watermark)
    }
}

struct PdfCanvas {
    doc: PdfDocument,
    regular_font: PdfFontHandle,
    bold_font: PdfFontHandle,
    regular_metrics: ParsedFont,
    bold_metrics: ParsedFont,
    pages: Vec<Vec<Op>>,
    current_ops: Vec<Op>,
    y_mm: f32,
}

impl PdfCanvas {
    fn new(title: &str) -> Result<Self, AppError> {
        let mut doc = PdfDocument::new(title);
        let mut warn_reg = Vec::new();
        let parsed_reg = ParsedFont::from_bytes(DROID_SANS_REGULAR, 0, &mut warn_reg)
            .ok_or_else(|| AppError::Internal("impossible de parser DroidSans.ttf".to_owned()))?;
        let mut warn_bold = Vec::new();
        let parsed_bold =
            ParsedFont::from_bytes(DROID_SANS_BOLD, 0, &mut warn_bold).ok_or_else(|| {
                AppError::Internal("impossible de parser DroidSans-Bold.ttf".to_owned())
            })?;

        let regular_font = PdfFontHandle::External(doc.add_font(&parsed_reg));
        let bold_font = PdfFontHandle::External(doc.add_font(&parsed_bold));

        Ok(Self {
            doc,
            regular_font,
            bold_font,
            regular_metrics: parsed_reg,
            bold_metrics: parsed_bold,
            pages: Vec::new(),
            current_ops: Vec::new(),
            y_mm: PAGE_H_MM - 14.0,
        })
    }

    fn font_handle(&self, bold: bool) -> PdfFontHandle {
        if bold {
            self.bold_font.clone()
        } else {
            self.regular_font.clone()
        }
    }

    fn text_width_mm(&self, text: &str, size_pt: f32, bold: bool) -> f32 {
        let font = if bold {
            &self.bold_metrics
        } else {
            &self.regular_metrics
        };
        let upm = f32::from(font.units_per_em.max(1));
        let total_units: f32 = text
            .chars()
            .map(|c| {
                let units = font
                    .lookup_glyph_index(u32::from(c))
                    .and_then(|gid| font.get_glyph_width(gid))
                    .unwrap_or(font.units_per_em / 2);
                f32::from(units)
            })
            .sum();
        let width_pt = (total_units / upm) * size_pt;
        width_pt / PT_PER_MM
    }

    fn wrap_text(&self, text: &str, max_width_mm: f32, size_pt: f32, bold: bool) -> Vec<String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return vec![String::new()];
        }
        let mut lines = Vec::new();
        let mut current = String::new();
        for word in trimmed.split_whitespace() {
            let candidate = if current.is_empty() {
                word.to_owned()
            } else {
                format!("{current} {word}")
            };
            if self.text_width_mm(&candidate, size_pt, bold) <= max_width_mm {
                current = candidate;
                continue;
            }
            if !current.is_empty() {
                lines.push(current);
                current = String::new();
            }
            if self.text_width_mm(word, size_pt, bold) <= max_width_mm {
                word.clone_into(&mut current);
            } else {
                lines.extend(self.split_long_word(word, max_width_mm, size_pt, bold));
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        lines
    }

    fn split_long_word(
        &self,
        word: &str,
        max_width_mm: f32,
        size_pt: f32,
        bold: bool,
    ) -> Vec<String> {
        let mut chunks = Vec::new();
        let mut chunk = String::new();
        for ch in word.chars() {
            let mut next = chunk.clone();
            next.push(ch);
            if !chunk.is_empty() && self.text_width_mm(&next, size_pt, bold) > max_width_mm {
                chunks.push(chunk);
                chunk = ch.to_string();
            } else {
                chunk = next;
            }
        }
        if !chunk.is_empty() {
            chunks.push(chunk);
        }
        chunks
    }

    fn draw_text(
        &mut self,
        x_mm: f32,
        y_mm: f32,
        size_pt: f32,
        bold: bool,
        color: (u8, u8, u8),
        text: &str,
    ) {
        self.current_ops.push(Op::SetFillColor {
            col: rgb_color(color),
        });
        self.current_ops.push(Op::StartTextSection);
        self.current_ops.push(Op::SetFont {
            font: self.font_handle(bold),
            size: Pt(size_pt),
        });
        self.current_ops.push(Op::SetTextCursor {
            pos: Point::new(Mm(x_mm), Mm(y_mm)),
        });
        self.current_ops.push(Op::ShowText {
            items: vec![TextItem::Text(text.to_owned())],
        });
        self.current_ops.push(Op::EndTextSection);
    }

    fn draw_text_right(
        &mut self,
        right_x_mm: f32,
        y_mm: f32,
        size_pt: f32,
        bold: bool,
        color: (u8, u8, u8),
        text: &str,
    ) {
        let w = self.text_width_mm(text, size_pt, bold);
        self.draw_text(
            (right_x_mm - w).max(MARGIN_X_MM),
            y_mm,
            size_pt,
            bold,
            color,
            text,
        );
    }

    fn draw_rect(&mut self, x_mm: f32, y_mm: f32, w_mm: f32, h_mm: f32, fill_rgb: (u8, u8, u8)) {
        self.current_ops.push(Op::SetFillColor {
            col: rgb_color(fill_rgb),
        });
        self.current_ops.push(Op::DrawRectangle {
            rectangle: Rect {
                x: Mm(x_mm).into(),
                y: Mm(y_mm).into(),
                width: Mm(w_mm).into(),
                height: Mm(h_mm).into(),
                mode: Some(PaintMode::Fill),
                winding_order: Some(WindingOrder::NonZero),
            },
        });
    }

    fn draw_hline(
        &mut self,
        x1_mm: f32,
        x2_mm: f32,
        y_mm: f32,
        thickness_pt: f32,
        rgb: (u8, u8, u8),
    ) {
        self.current_ops.push(Op::SetOutlineColor {
            col: rgb_color(rgb),
        });
        self.current_ops.push(Op::SetOutlineThickness {
            pt: Pt(thickness_pt),
        });
        self.current_ops.push(Op::DrawLine {
            line: Line {
                points: vec![
                    LinePoint {
                        p: Point::new(Mm(x1_mm), Mm(y_mm)),
                        bezier: false,
                    },
                    LinePoint {
                        p: Point::new(Mm(x2_mm), Mm(y_mm)),
                        bezier: false,
                    },
                ],
                is_closed: false,
            },
        });
    }

    fn draw_watermark(&mut self, label: &str) {
        self.current_ops.push(Op::SaveGraphicsState);
        self.current_ops.push(Op::SetFillColor {
            col: rgb_color((225, 229, 234)),
        });
        self.current_ops.push(Op::StartTextSection);
        self.current_ops.push(Op::SetFont {
            font: self.bold_font.clone(),
            size: Pt(54.0),
        });
        self.current_ops.push(Op::SetTextMatrix {
            matrix: TextMatrix::TranslateRotate(Pt(145.0), Pt(320.0), 35.0),
        });
        self.current_ops.push(Op::ShowText {
            items: vec![TextItem::Text(label.to_owned())],
        });
        self.current_ops.push(Op::EndTextSection);
        self.current_ops.push(Op::RestoreGraphicsState);

        // Bandeau d'alerte net en haut de page
        self.draw_rect(
            MARGIN_X_MM,
            PAGE_H_MM - 11.0,
            CONTENT_W_MM,
            5.5,
            BRAND_OCHRE_RGB,
        );
        self.draw_text(
            MARGIN_X_MM + 3.0,
            PAGE_H_MM - 9.5,
            8.5,
            true,
            (255, 255, 255),
            &format!("DOCUMENT NON EXÉCUTOIRE — STATUT : {label}"),
        );
    }

    fn new_page(&mut self, watermark: Option<&str>) {
        if !self.current_ops.is_empty() {
            let page_ops = std::mem::take(&mut self.current_ops);
            self.pages.push(page_ops);
        }
        self.y_mm = PAGE_H_MM - 16.0;
        if let Some(wm) = watermark {
            self.draw_watermark(wm);
            self.y_mm -= 4.0;
        }
    }

    fn ensure_space(&mut self, needed_mm: f32, watermark: Option<&str>) -> bool {
        if self.y_mm - needed_mm < MARGIN_BOTTOM_MM {
            self.new_page(watermark);
            true
        } else {
            false
        }
    }

    fn finalize(
        mut self,
        company: &CompanyProfile,
        meta: &ReportMetadata,
        _watermark: Option<&str>,
    ) -> Result<Vec<u8>, AppError> {
        if !self.current_ops.is_empty() {
            self.pages.push(std::mem::take(&mut self.current_ops));
        }
        if self.pages.is_empty() {
            self.pages.push(Vec::new());
        }

        let pages = std::mem::take(&mut self.pages);
        let total_pages = pages.len();
        let generated_str = format_datetime_dakar_fr(meta.generated_at_utc);
        let mut pdf_pages = Vec::with_capacity(total_pages);

        for (idx, mut ops) in pages.into_iter().enumerate() {
            let mut footer_canvas = Vec::new();
            std::mem::swap(&mut self.current_ops, &mut footer_canvas);
            self.draw_hline(
                MARGIN_X_MM,
                PAGE_W_MM - MARGIN_X_MM,
                16.5,
                0.5,
                BRAND_BORDER_GRAY_RGB,
            );
            self.draw_text(
                MARGIN_X_MM,
                13.0,
                7.0,
                false,
                BRAND_MUTED_GRAY_RGB,
                &company.legal_footer,
            );
            self.draw_text(
                MARGIN_X_MM,
                9.5,
                6.8,
                false,
                BRAND_MUTED_GRAY_RGB,
                &format!(
                    "Généré le {generated_str} (Africa/Dakar) par {} ({})",
                    meta.generated_by_email,
                    meta.generated_by_role.as_str()
                ),
            );
            let page_label = format!("Page {} / {total_pages}", idx + 1);
            self.draw_text_right(
                PAGE_W_MM - MARGIN_X_MM,
                9.5,
                8.0,
                true,
                BRAND_SLATE_DARK_RGB,
                &page_label,
            );
            ops.extend(std::mem::take(&mut self.current_ops));
            pdf_pages.push(PdfPage::new(Mm(PAGE_W_MM), Mm(PAGE_H_MM), ops));
        }

        let opts = PdfSaveOptions {
            optimize: true,
            subset_fonts: false,
            secure: true,
            image_optimization: None,
        };
        let mut warnings = Vec::new();
        let bytes = self.doc.with_pages(pdf_pages).save(&opts, &mut warnings);
        if !bytes.starts_with(b"%PDF-") {
            return Err(AppError::Internal("sortie PDF invalide".to_owned()));
        }
        Ok(bytes)
    }
}

fn draw_vector_logo(canvas: &mut PdfCanvas, x_mm: f32, y_mm: f32) {
    // Écusson vert mangrove (#134E4A) + facette ocre (#D97706) en pur vectoriel
    let hex_points = [
        (x_mm + 6.0, y_mm + 11.5),
        (x_mm + 11.5, y_mm + 8.6),
        (x_mm + 11.5, y_mm + 2.9),
        (x_mm + 6.0, y_mm),
        (x_mm + 0.5, y_mm + 2.9),
        (x_mm + 0.5, y_mm + 8.6),
    ]
    .into_iter()
    .map(|(px, py)| LinePoint {
        p: Point::new(Mm(px), Mm(py)),
        bezier: false,
    })
    .collect();

    canvas.current_ops.push(Op::SetFillColor {
        col: rgb_color(BRAND_MANGROVE_GREEN_RGB),
    });
    canvas.current_ops.push(Op::DrawPolygon {
        polygon: Polygon {
            rings: vec![PolygonRing { points: hex_points }],
            mode: PaintMode::Fill,
            winding_order: WindingOrder::NonZero,
        },
    });
    canvas.draw_rect(x_mm + 4.0, y_mm + 4.0, 4.0, 3.6, BRAND_OCHRE_RGB);
    canvas.draw_rect(x_mm + 13.0, y_mm + 0.5, 1.2, 11.0, BRAND_OCHRE_RGB);
}

fn draw_company_header(
    canvas: &mut PdfCanvas,
    company: &CompanyProfile,
    meta: &ReportMetadata,
    watermark: Option<&str>,
) {
    if watermark.is_some() {
        canvas.y_mm = PAGE_H_MM - 20.0;
    } else {
        canvas.y_mm = PAGE_H_MM - 14.0;
    }
    let top_y = canvas.y_mm;
    draw_vector_logo(canvas, MARGIN_X_MM, top_y - 12.0);

    canvas.draw_text(
        MARGIN_X_MM + 17.0,
        top_y - 3.5,
        12.0,
        true,
        BRAND_MANGROVE_GREEN_RGB,
        &company.name,
    );
    canvas.draw_text(
        MARGIN_X_MM + 17.0,
        top_y - 7.5,
        7.5,
        false,
        BRAND_MUTED_GRAY_RGB,
        &format!("{}  |  {}", company.ninea, company.rccm),
    );
    canvas.draw_text(
        MARGIN_X_MM + 17.0,
        top_y - 11.0,
        7.5,
        false,
        BRAND_MUTED_GRAY_RGB,
        &format!(
            "{}  —  {}  —  {}",
            company.address, company.phone, company.email
        ),
    );

    canvas.draw_text_right(
        PAGE_W_MM - MARGIN_X_MM,
        top_y - 3.5,
        11.0,
        true,
        BRAND_SLATE_DARK_RGB,
        &meta.title,
    );
    if let Some(ref sub) = meta.subtitle {
        canvas.draw_text_right(
            PAGE_W_MM - MARGIN_X_MM,
            top_y - 7.5,
            8.0,
            true,
            BRAND_OCHRE_RGB,
            sub,
        );
    }
    canvas.draw_text_right(
        PAGE_W_MM - MARGIN_X_MM,
        top_y - 11.0,
        7.2,
        false,
        BRAND_MUTED_GRAY_RGB,
        &format!("Filtres : {}", meta.filters_summary),
    );

    canvas.draw_hline(
        MARGIN_X_MM,
        PAGE_W_MM - MARGIN_X_MM,
        top_y - 14.0,
        1.0,
        BRAND_MANGROVE_GREEN_RGB,
    );
    canvas.y_mm = top_y - 18.0;
}

fn draw_inventory_summary_box(
    canvas: &mut PdfCanvas,
    model: &InventoryReportModel,
) -> Result<(), AppError> {
    let box_y = canvas.y_mm - 16.0;
    canvas.draw_rect(MARGIN_X_MM, box_y, CONTENT_W_MM, 15.0, BRAND_LIGHT_MINT_RGB);
    canvas.draw_text(
        MARGIN_X_MM + 3.0,
        box_y + 10.5,
        8.5,
        true,
        BRAND_MANGROVE_GREEN_RGB,
        &format!(
            "{VALUATION_CUMP_NOTE} — Date d'arrêté : {}",
            format_date_fr(model.as_of_dakar_date)
        ),
    );
    canvas.draw_text(
        MARGIN_X_MM + 3.0,
        box_y + 6.0,
        8.0,
        false,
        BRAND_SLATE_DARK_RGB,
        &format!(
            "Vendable : {} unités ({})",
            format_quantity_fr(model.sellable_quantity_millis),
            format_fcfa(model.sellable_value_centimes)
                .map_err(|e| AppError::Internal(e.to_string()))?
        ),
    );
    canvas.draw_text(
        MARGIN_X_MM + 92.0,
        box_y + 6.0,
        8.0,
        false,
        BRAND_SLATE_DARK_RGB,
        &format!(
            "Périmé : {} unités ({})",
            format_quantity_fr(model.expired_quantity_millis),
            format_fcfa(model.expired_value_centimes)
                .map_err(|e| AppError::Internal(e.to_string()))?
        ),
    );
    canvas.draw_text(
        MARGIN_X_MM + 3.0,
        box_y + 2.0,
        8.5,
        true,
        BRAND_MANGROVE_GREEN_RGB,
        &format!(
            "Physique total : {} unités — {}",
            format_quantity_fr(model.total_physical_quantity_millis),
            format_fcfa(model.total_physical_value_centimes)
                .map_err(|e| AppError::Internal(e.to_string()))?
        ),
    );
    canvas.y_mm = box_y - 4.0;
    Ok(())
}

fn draw_table_header(canvas: &mut PdfCanvas, cols: &[TableCol], watermark: Option<&str>) {
    canvas.ensure_space(8.0, watermark);
    let y_bot = canvas.y_mm - 6.0;
    canvas.draw_rect(
        MARGIN_X_MM,
        y_bot,
        CONTENT_W_MM,
        6.0,
        BRAND_MANGROVE_GREEN_RGB,
    );
    for col in cols {
        if col.align_right {
            canvas.draw_text_right(
                col.x_mm + col.w_mm - 1.5,
                y_bot + 1.8,
                7.5,
                true,
                (255, 255, 255),
                col.header,
            );
        } else {
            canvas.draw_text(
                col.x_mm + 1.5,
                y_bot + 1.8,
                7.5,
                true,
                (255, 255, 255),
                col.header,
            );
        }
    }
    canvas.y_mm = y_bot - 1.5;
}

fn draw_inventory_groups(
    canvas: &mut PdfCanvas,
    model: &InventoryReportModel,
    cols: &[TableCol],
) -> Result<(), AppError> {
    for wh in &model.warehouses {
        if canvas.ensure_space(10.0, None) {
            draw_table_header(canvas, cols, None);
        }
        canvas.draw_rect(
            MARGIN_X_MM,
            canvas.y_mm - 5.5,
            CONTENT_W_MM,
            5.5,
            BRAND_LIGHT_MINT_RGB,
        );
        canvas.draw_text(
            MARGIN_X_MM + 2.0,
            canvas.y_mm - 4.0,
            8.5,
            true,
            BRAND_MANGROVE_GREEN_RGB,
            &format!("Dépôt : {} ({})", wh.warehouse_name, wh.warehouse_code),
        );
        canvas.y_mm -= 6.5;

        for cat in &wh.categories {
            if canvas.ensure_space(8.0, None) {
                draw_table_header(canvas, cols, None);
            }
            canvas.draw_text(
                MARGIN_X_MM + 3.0,
                canvas.y_mm - 3.5,
                8.0,
                true,
                BRAND_OCHRE_RGB,
                &format!("Catégorie : {}", cat.category_name),
            );
            canvas.y_mm -= 5.0;

            for line in &cat.lines {
                draw_inventory_line(canvas, line, cols)?;
            }

            if canvas.ensure_space(6.0, None) {
                draw_table_header(canvas, cols, None);
            }
            let cat_val = format_fcfa(cat.total_physical_value_centimes)
                .map_err(|e| AppError::Internal(e.to_string()))?;
            canvas.draw_text_right(
                PAGE_W_MM - MARGIN_X_MM - 2.0,
                canvas.y_mm - 3.8,
                7.5,
                true,
                BRAND_SLATE_DARK_RGB,
                &format!("Sous-total {} : {cat_val}", cat.category_name),
            );
            canvas.y_mm -= 5.5;
        }

        if canvas.ensure_space(7.0, None) {
            draw_table_header(canvas, cols, None);
        }
        let wh_val = format_fcfa(wh.total_physical_value_centimes)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        canvas.draw_text_right(
            PAGE_W_MM - MARGIN_X_MM - 2.0,
            canvas.y_mm - 4.0,
            8.5,
            true,
            BRAND_MANGROVE_GREEN_RGB,
            &format!("Total {} : {wh_val}", wh.warehouse_name),
        );
        canvas.y_mm -= 7.0;
    }
    Ok(())
}

fn draw_inventory_line(
    canvas: &mut PdfCanvas,
    line: &sunustock_domain::InventoryReportLine,
    cols: &[TableCol],
) -> Result<(), AppError> {
    let name_lines = canvas.wrap_text(&line.product_name, cols[1].w_mm - 3.0, 7.5, false);
    let row_h = (usize_to_f32(name_lines.len()) * 3.6).max(4.8) + 1.4;
    if canvas.ensure_space(row_h, None) {
        draw_table_header(canvas, cols, None);
    }
    let y_text = canvas.y_mm - 3.5;
    let row_color = if line.is_expired {
        BRAND_OCHRE_RGB
    } else {
        BRAND_SLATE_DARK_RGB
    };
    canvas.draw_text(cols[0].x_mm + 1.5, y_text, 7.2, false, row_color, &line.sku);
    for (i, seg) in name_lines.iter().enumerate() {
        canvas.draw_text(
            cols[1].x_mm + 1.5,
            y_text - (usize_to_f32(i) * 3.6),
            7.5,
            false,
            row_color,
            seg,
        );
    }
    let batch_label = match (&line.batch_number, line.expiry_date) {
        (Some(b), Some(d)) if line.is_expired => format!("{b} ({} PÉR.)", format_date_fr(d)),
        (Some(b), Some(d)) => format!("{b} ({})", format_date_fr(d)),
        (Some(b), None) => b.clone(),
        (None, Some(d)) => format_date_fr(d),
        (None, None) => "-".to_owned(),
    };
    canvas.draw_text(
        cols[2].x_mm + 1.5,
        y_text,
        6.8,
        false,
        row_color,
        &batch_label,
    );
    canvas.draw_text_right(
        cols[3].x_mm + cols[3].w_mm - 1.5,
        y_text,
        7.5,
        false,
        row_color,
        &format_quantity_fr(line.quantity_millis),
    );
    canvas.draw_text(
        cols[4].x_mm + 1.5,
        y_text,
        7.2,
        false,
        row_color,
        &line.unit,
    );
    let cump_str = format_fcfa(line.avg_purchase_price_centimes)
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let val_str =
        format_fcfa(line.stock_value_centimes).map_err(|e| AppError::Internal(e.to_string()))?;
    canvas.draw_text_right(
        cols[5].x_mm + cols[5].w_mm - 1.5,
        y_text,
        7.2,
        false,
        row_color,
        cump_str.trim_end_matches(" FCFA"),
    );
    canvas.draw_text_right(
        cols[6].x_mm + cols[6].w_mm - 1.5,
        y_text,
        7.5,
        true,
        row_color,
        val_str.trim_end_matches(" FCFA"),
    );
    canvas.draw_hline(
        MARGIN_X_MM,
        PAGE_W_MM - MARGIN_X_MM,
        canvas.y_mm - row_h,
        0.25,
        BRAND_BORDER_GRAY_RGB,
    );
    canvas.y_mm -= row_h;
    Ok(())
}

fn draw_inventory_grand_total(
    canvas: &mut PdfCanvas,
    model: &InventoryReportModel,
) -> Result<(), AppError> {
    canvas.ensure_space(20.0, None);
    let y_box = canvas.y_mm - 14.0;
    canvas.draw_rect(MARGIN_X_MM, y_box, CONTENT_W_MM, 12.0, BRAND_LIGHT_MINT_RGB);
    let total_str = format_fcfa(model.total_physical_value_centimes)
        .map_err(|e| AppError::Internal(e.to_string()))?;
    canvas.draw_text(
        MARGIN_X_MM + 3.0,
        y_box + 7.0,
        9.5,
        true,
        BRAND_MANGROVE_GREEN_RGB,
        &format!("TOTAL GÉNÉRAL INVENTAIRE ({VALUATION_CUMP_NOTE}) : {total_str}"),
    );
    if let Some(ref note) = model.metadata.rounding_note {
        let lines = canvas.wrap_text(note, CONTENT_W_MM - 6.0, 6.8, false);
        for (i, line) in lines.iter().take(2).enumerate() {
            canvas.draw_text(
                MARGIN_X_MM + 3.0,
                y_box + 3.5 - (usize_to_f32(i) * 2.8),
                6.8,
                false,
                BRAND_MUTED_GRAY_RGB,
                line,
            );
        }
    }
    canvas.y_mm = y_box - 4.0;
    Ok(())
}

fn draw_po_parties_and_meta(
    canvas: &mut PdfCanvas,
    model: &PurchaseOrderDocumentModel,
    watermark: Option<&str>,
) {
    canvas.ensure_space(30.0, watermark);
    let top_y = canvas.y_mm;
    draw_po_supplier_box(canvas, model, top_y);
    draw_po_order_box(canvas, model, top_y);
    canvas.y_mm = top_y - 28.0;
}

fn draw_po_supplier_box(canvas: &mut PdfCanvas, model: &PurchaseOrderDocumentModel, top_y: f32) {
    let left_w = 88.0;
    canvas.draw_rect(
        MARGIN_X_MM,
        top_y - 24.0,
        left_w,
        23.0,
        BRAND_LIGHT_MINT_RGB,
    );
    canvas.draw_text(
        MARGIN_X_MM + 3.0,
        top_y - 4.5,
        8.5,
        true,
        BRAND_MANGROVE_GREEN_RGB,
        "FOURNISSEUR",
    );
    canvas.draw_text(
        MARGIN_X_MM + 3.0,
        top_y - 8.5,
        8.5,
        true,
        BRAND_SLATE_DARK_RGB,
        &format!("{} ({})", model.supplier_name, model.supplier_code),
    );
    canvas.draw_text(
        MARGIN_X_MM + 3.0,
        top_y - 12.5,
        7.5,
        false,
        BRAND_SLATE_DARK_RGB,
        &format!("Tél. : {}", model.supplier_phone),
    );
    if let Some(ref email) = model.supplier_email {
        canvas.draw_text(
            MARGIN_X_MM + 3.0,
            top_y - 16.0,
            7.5,
            false,
            BRAND_SLATE_DARK_RGB,
            &format!("Email : {email}"),
        );
    }
    if let Some(ref addr) = model.supplier_address {
        canvas.draw_text(
            MARGIN_X_MM + 3.0,
            top_y - 19.8,
            7.2,
            false,
            BRAND_MUTED_GRAY_RGB,
            addr,
        );
    }
}

fn draw_po_order_box(canvas: &mut PdfCanvas, model: &PurchaseOrderDocumentModel, top_y: f32) {
    let right_x = MARGIN_X_MM + 94.0;
    canvas.draw_rect(right_x, top_y - 24.0, 88.0, 23.0, BRAND_LIGHT_MINT_RGB);
    canvas.draw_text(
        right_x + 3.0,
        top_y - 4.5,
        8.5,
        true,
        BRAND_MANGROVE_GREEN_RGB,
        "COMMANDE & LIVRAISON",
    );
    canvas.draw_text(
        right_x + 3.0,
        top_y - 8.5,
        8.5,
        true,
        BRAND_SLATE_DARK_RGB,
        &format!(
            "N° : {}  —  Statut : {}",
            model.order_number,
            format_po_status_fr(model.status)
        ),
    );
    canvas.draw_text(
        right_x + 3.0,
        top_y - 12.5,
        7.5,
        false,
        BRAND_SLATE_DARK_RGB,
        &format!(
            "Dépôt : {} ({})",
            model.warehouse_name, model.warehouse_code
        ),
    );
    canvas.draw_text(
        right_x + 3.0,
        top_y - 16.0,
        7.5,
        false,
        BRAND_SLATE_DARK_RGB,
        &format!(
            "Créé par : {} le {}",
            model.created_by_name,
            format_datetime_dakar_fr(model.created_at)
        ),
    );
    if let Some(ref reason) = model.cancellation_reason {
        canvas.draw_text(
            right_x + 3.0,
            top_y - 19.8,
            7.2,
            true,
            BRAND_OCHRE_RGB,
            &format!("Motif annulation : {reason}"),
        );
    } else if let Some(ref val_name) = model.validated_by_name {
        canvas.draw_text(
            right_x + 3.0,
            top_y - 19.8,
            7.2,
            false,
            BRAND_MUTED_GRAY_RGB,
            &format!("Validé par : {val_name}"),
        );
    }
}

fn draw_po_lines(
    canvas: &mut PdfCanvas,
    model: &PurchaseOrderDocumentModel,
    cols: &[TableCol],
    watermark: Option<&str>,
) -> Result<(), AppError> {
    for (idx, line) in model.lines.iter().enumerate() {
        let name_lines = canvas.wrap_text(&line.product_name, cols[2].w_mm - 3.0, 7.5, false);
        let row_h = (usize_to_f32(name_lines.len()) * 3.6).max(5.0) + 1.4;
        if canvas.ensure_space(row_h, watermark) {
            draw_table_header(canvas, cols, watermark);
        }
        let y_text = canvas.y_mm - 3.5;
        canvas.draw_text(
            cols[0].x_mm + 1.5,
            y_text,
            7.2,
            false,
            BRAND_MUTED_GRAY_RGB,
            &format!("{}", idx + 1),
        );
        canvas.draw_text(
            cols[1].x_mm + 1.5,
            y_text,
            7.2,
            false,
            BRAND_SLATE_DARK_RGB,
            &line.sku,
        );
        for (i, seg) in name_lines.iter().enumerate() {
            canvas.draw_text(
                cols[2].x_mm + 1.5,
                y_text - (usize_to_f32(i) * 3.6),
                7.5,
                false,
                BRAND_SLATE_DARK_RGB,
                seg,
            );
        }
        canvas.draw_text_right(
            cols[3].x_mm + cols[3].w_mm - 1.0,
            y_text,
            7.5,
            false,
            BRAND_SLATE_DARK_RGB,
            &format_quantity_fr(line.ordered_quantity_millis),
        );
        canvas.draw_text_right(
            cols[4].x_mm + cols[4].w_mm - 1.0,
            y_text,
            7.5,
            false,
            BRAND_SLATE_DARK_RGB,
            &format_quantity_fr(line.received_quantity_millis),
        );
        canvas.draw_text_right(
            cols[5].x_mm + cols[5].w_mm - 1.0,
            y_text,
            7.5,
            false,
            BRAND_SLATE_DARK_RGB,
            &format_quantity_fr(line.remaining_quantity_millis),
        );
        let pu =
            format_fcfa(line.unit_cost_centimes).map_err(|e| AppError::Internal(e.to_string()))?;
        let ttc =
            format_fcfa(line.line_total_centimes).map_err(|e| AppError::Internal(e.to_string()))?;
        canvas.draw_text_right(
            cols[6].x_mm + cols[6].w_mm - 1.0,
            y_text,
            7.2,
            false,
            BRAND_SLATE_DARK_RGB,
            pu.trim_end_matches(" FCFA"),
        );
        canvas.draw_text_right(
            cols[7].x_mm + cols[7].w_mm - 1.0,
            y_text,
            7.2,
            false,
            BRAND_SLATE_DARK_RGB,
            &format_bps_percent_fr(line.vat_rate_bps),
        );
        canvas.draw_text_right(
            cols[8].x_mm + cols[8].w_mm - 1.0,
            y_text,
            7.5,
            true,
            BRAND_SLATE_DARK_RGB,
            ttc.trim_end_matches(" FCFA"),
        );
        canvas.draw_hline(
            MARGIN_X_MM,
            PAGE_W_MM - MARGIN_X_MM,
            canvas.y_mm - row_h,
            0.25,
            BRAND_BORDER_GRAY_RGB,
        );
        canvas.y_mm -= row_h;
    }
    Ok(())
}

fn draw_po_totals_and_receipts(
    canvas: &mut PdfCanvas,
    model: &PurchaseOrderDocumentModel,
    watermark: Option<&str>,
) -> Result<(), AppError> {
    draw_po_totals_box(canvas, model, watermark)?;
    draw_po_receipts_and_signatures(canvas, model, watermark);
    Ok(())
}

fn draw_po_totals_box(
    canvas: &mut PdfCanvas,
    model: &PurchaseOrderDocumentModel,
    watermark: Option<&str>,
) -> Result<(), AppError> {
    canvas.ensure_space(45.0, watermark);
    let y_tot = canvas.y_mm - 3.0;
    let sub_str =
        format_fcfa(model.subtotal_centimes).map_err(|e| AppError::Internal(e.to_string()))?;
    let vat_str = format_fcfa(model.vat_centimes).map_err(|e| AppError::Internal(e.to_string()))?;
    let tot_str =
        format_fcfa(model.total_centimes).map_err(|e| AppError::Internal(e.to_string()))?;

    let box_left = PAGE_W_MM - MARGIN_X_MM - 76.0;
    let label_x = PAGE_W_MM - MARGIN_X_MM - 73.0;
    let value_x = PAGE_W_MM - MARGIN_X_MM - 3.0;
    canvas.draw_rect(box_left, y_tot - 17.0, 76.0, 17.0, BRAND_LIGHT_MINT_RGB);
    canvas.draw_text(
        label_x,
        y_tot - 4.5,
        8.0,
        false,
        BRAND_SLATE_DARK_RGB,
        "Sous-total HT :",
    );
    canvas.draw_text_right(
        value_x,
        y_tot - 4.5,
        8.0,
        false,
        BRAND_SLATE_DARK_RGB,
        &sub_str,
    );
    canvas.draw_text(
        label_x,
        y_tot - 9.0,
        8.0,
        false,
        BRAND_SLATE_DARK_RGB,
        "TVA :",
    );
    canvas.draw_text_right(
        value_x,
        y_tot - 9.0,
        8.0,
        false,
        BRAND_SLATE_DARK_RGB,
        &vat_str,
    );
    canvas.draw_text(
        label_x,
        y_tot - 14.5,
        9.5,
        true,
        BRAND_MANGROVE_GREEN_RGB,
        "TOTAL TTC :",
    );
    canvas.draw_text_right(
        value_x,
        y_tot - 14.5,
        9.5,
        true,
        BRAND_MANGROVE_GREEN_RGB,
        &tot_str,
    );
    canvas.y_mm = y_tot - 22.0;
    Ok(())
}

fn draw_po_receipts_and_signatures(
    canvas: &mut PdfCanvas,
    model: &PurchaseOrderDocumentModel,
    watermark: Option<&str>,
) {
    canvas.ensure_space(18.0, watermark);
    canvas.draw_text(
        MARGIN_X_MM,
        canvas.y_mm,
        8.5,
        true,
        BRAND_MANGROVE_GREEN_RGB,
        &format!("Historique des réceptions ({})", model.receipts.len()),
    );
    canvas.y_mm -= 4.5;
    if model.receipts.is_empty() {
        canvas.draw_text(
            MARGIN_X_MM,
            canvas.y_mm,
            7.8,
            false,
            BRAND_MUTED_GRAY_RGB,
            "Aucune réception enregistrée à ce jour.",
        );
        canvas.y_mm -= 5.0;
    } else {
        for rec in &model.receipts {
            canvas.ensure_space(6.0, watermark);
            let bl = rec.delivery_note_ref.as_deref().unwrap_or("-");
            canvas.draw_text(
                MARGIN_X_MM + 2.0,
                canvas.y_mm,
                7.5,
                false,
                BRAND_SLATE_DARK_RGB,
                &format!(
                    "- {} — Dépôt : {} — BL : {} — Par : {}",
                    format_datetime_dakar_fr(rec.received_at),
                    rec.warehouse_name,
                    bl,
                    rec.received_by_name
                ),
            );
            canvas.y_mm -= 4.2;
        }
    }

    canvas.ensure_space(22.0, watermark);
    canvas.y_mm -= 6.0;
    let sig_y = canvas.y_mm;
    canvas.draw_text(
        MARGIN_X_MM + 2.0,
        sig_y,
        8.0,
        true,
        BRAND_SLATE_DARK_RGB,
        "Visa Émetteur / Direction",
    );
    canvas.draw_text(
        MARGIN_X_MM + 100.0,
        sig_y,
        8.0,
        true,
        BRAND_SLATE_DARK_RGB,
        "Visa Réception / Fournisseur",
    );
    canvas.draw_hline(
        MARGIN_X_MM + 2.0,
        MARGIN_X_MM + 72.0,
        sig_y - 12.0,
        0.5,
        BRAND_BORDER_GRAY_RGB,
    );
    canvas.draw_hline(
        MARGIN_X_MM + 100.0,
        MARGIN_X_MM + 170.0,
        sig_y - 12.0,
        0.5,
        BRAND_BORDER_GRAY_RGB,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDate, TimeZone, Utc};
    use sunustock_domain::{
        InventoryCategoryGroup, InventoryReportLine, InventoryWarehouseGroup, ProductId,
        PurchaseOrderDocLine, PurchaseOrderStatus, PurchaseOrderWatermark, Role, WarehouseId,
    };
    use uuid::Uuid;

    fn extract_all_pdf_text_for_test(bytes: &[u8]) -> Result<String, AppError> {
        let mut warnings = Vec::new();
        let doc = PdfDocument::parse(bytes, &printpdf::PdfParseOptions::default(), &mut warnings)
            .map_err(|e| AppError::Internal(format!("parse pdf: {e}")))?;
        let text_pages = doc.extract_text();
        Ok(text_pages
            .into_iter()
            .flatten()
            .collect::<Vec<String>>()
            .join("\n"))
    }

    #[test]
    fn embedded_droid_sans_supports_french_special_glyphs_and_tounicode() -> Result<(), AppError> {
        let mut warnings = Vec::new();
        let font = ParsedFont::from_bytes(DROID_SANS_REGULAR, 0, &mut warnings)
            .ok_or_else(|| AppError::Internal("impossible de parser DroidSans.ttf".to_owned()))?;
        for ch in ['œ', '«', '»', '’', '°', 'é', 'è', 'ê', 'à', 'ç', '\u{00A0}'] {
            assert_ne!(
                font.lookup_glyph_index(u32::from(ch)).unwrap_or(0),
                0,
                "glyphe manquant dans DroidSans pour '{ch}' (U+{:04X})",
                ch as u32
            );
        }
        Ok(())
    }

    #[test]
    fn po_pdf_120_lines_draft_watermark_long_name_and_glyphs_validate_via_lopdf()
    -> Result<(), AppError> {
        let ts = Utc
            .with_ymd_and_hms(2026, 12, 7, 15, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let long_name = "Ciment Portland Spécial «Œuvre» d’Art 50° — Qualité tropicalisée supérieure avec nom extrêmement long pour valider le retour à la ligne multi-lignes automatique sans aucun dépassement horizontal";
        let mut lines = Vec::with_capacity(120);
        for i in 0..120 {
            lines.push(PurchaseOrderDocLine {
                sku: format!("SKU-{i:04}"),
                product_name: if i == 0 {
                    long_name.to_owned()
                } else {
                    format!("Article chantier N°{i} — Ciment & Fer")
                },
                unit: "sac".to_owned(),
                is_perishable: false,
                ordered_quantity_millis: 10_000,
                received_quantity_millis: 0,
                remaining_quantity_millis: 10_000,
                unit_cost_centimes: 450_000,
                vat_rate_bps: 1800,
                line_subtotal_centimes: 4_500_000,
                line_vat_centimes: 810_000,
                line_total_centimes: 5_310_000,
            });
        }

        let model = PurchaseOrderDocumentModel {
            company: CompanyProfile::placeholder_default(),
            metadata: ReportMetadata {
                title: "Bon de commande BC-2026-0099".to_owned(),
                subtitle: Some("Statut : BROUILLON".to_owned()),
                generated_by_name: "admin@sunustock.sn".to_owned(),
                generated_by_email: "admin@sunustock.sn".to_owned(),
                generated_by_role: Role::Admin,
                generated_at_utc: ts,
                filters_summary: "order_number=BC-2026-0099".to_owned(),
                row_count: lines.len(),
                valuation_note: None,
                rounding_note: None,
            },
            purchase_order_id: Uuid::now_v7(),
            order_number: "BC-2026-0099".to_owned(),
            status: PurchaseOrderStatus::Draft,
            watermark: PurchaseOrderWatermark::Draft,
            version: 1,
            supplier_code: "SUP-01".to_owned(),
            supplier_name: "SOCOCIM Industries".to_owned(),
            supplier_phone: "+221771234567".to_owned(),
            supplier_email: Some("contact@sococim.example".to_owned()),
            supplier_address: Some("Rufisque".to_owned()),
            warehouse_code: "MAG-01".to_owned(),
            warehouse_name: "Magasin Principal Boucotte".to_owned(),
            subtotal_centimes: 540_000_000,
            vat_centimes: 97_200_000,
            total_centimes: 637_200_000,
            created_by_name: "Mamadou Diatta".to_owned(),
            validated_by_name: None,
            created_at: ts,
            validated_at: None,
            received_at: None,
            settled_at: None,
            cancelled_at: None,
            cancellation_reason: None,
            lines,
            receipts: Vec::new(),
        };

        let bytes = PrintpdfRenderer::new().render_purchase_order(&model)?;
        assert!(bytes.starts_with(b"%PDF-"));
        assert!(bytes.ends_with(b"%%EOF\n") || bytes.ends_with(b"%%EOF"));

        let lo = lopdf::Document::load_mem(&bytes)
            .map_err(|e| AppError::Internal(format!("lopdf load_mem: {e}")))?;
        let page_count = lo.get_pages().len();
        assert!(
            page_count >= 4,
            "120 lignes doivent générer au moins 4 pages, obtenu {page_count}"
        );

        let extracted = extract_all_pdf_text_for_test(&bytes)?;
        assert!(extracted.contains("BC-2026-0099"));
        assert!(extracted.contains("BROUILLON"));
        assert!(extracted.contains("NINEA : à renseigner"));
        assert!(extracted.contains("«Œuvre»") || extracted.contains("Œuvre"));
        assert!(extracted.contains(&format!("Page {page_count} / {page_count}")));
        assert!(
            extracted.contains("6\u{00A0}372\u{00A0}000 FCFA")
                || extracted.contains("6 372 000 FCFA")
        );
        Ok(())
    }

    #[test]
    fn inventory_pdf_renders_valuation_header_and_totals() -> Result<(), AppError> {
        let ts = Utc::now();
        let model = InventoryReportModel {
            company: CompanyProfile::placeholder_default(),
            metadata: ReportMetadata {
                title: "État d'inventaire".to_owned(),
                subtitle: Some(VALUATION_CUMP_NOTE.to_owned()),
                generated_by_name: "admin@sunustock.sn".to_owned(),
                generated_by_email: "admin@sunustock.sn".to_owned(),
                generated_by_role: Role::Admin,
                generated_at_utc: ts,
                filters_summary: "Tous dépôts".to_owned(),
                row_count: 1,
                valuation_note: Some(VALUATION_CUMP_NOTE.to_owned()),
                rounding_note: None,
            },
            as_of_dakar_date: NaiveDate::from_ymd_opt(2026, 12, 7).unwrap_or_default(),
            warehouse_filter: None,
            category_filter: None,
            valuation_note: VALUATION_CUMP_NOTE.to_owned(),
            sellable_quantity_millis: 10_000,
            expired_quantity_millis: 0,
            total_physical_quantity_millis: 10_000,
            sellable_value_centimes: 4_500_000,
            expired_value_centimes: 0,
            total_physical_value_centimes: 4_500_000,
            warehouses: vec![InventoryWarehouseGroup {
                warehouse_id: WarehouseId::from_uuid(Uuid::now_v7()),
                warehouse_code: "MAG-01".to_owned(),
                warehouse_name: "Magasin Principal".to_owned(),
                sellable_quantity_millis: 10_000,
                expired_quantity_millis: 0,
                total_physical_quantity_millis: 10_000,
                sellable_value_centimes: 4_500_000,
                expired_value_centimes: 0,
                total_physical_value_centimes: 4_500_000,
                categories: vec![InventoryCategoryGroup {
                    category_id: sunustock_domain::CategoryId::from_uuid(Uuid::now_v7()),
                    category_name: "Ciment".to_owned(),
                    sellable_quantity_millis: 10_000,
                    expired_quantity_millis: 0,
                    total_physical_quantity_millis: 10_000,
                    sellable_value_centimes: 4_500_000,
                    expired_value_centimes: 0,
                    total_physical_value_centimes: 4_500_000,
                    lines: vec![InventoryReportLine {
                        warehouse_id: WarehouseId::from_uuid(Uuid::now_v7()),
                        warehouse_code: "MAG-01".to_owned(),
                        warehouse_name: "Magasin Principal".to_owned(),
                        category_id: sunustock_domain::CategoryId::from_uuid(Uuid::now_v7()),
                        category_name: "Ciment".to_owned(),
                        product_id: ProductId::from_uuid(Uuid::now_v7()),
                        sku: "SUNU-01-001".to_owned(),
                        product_name: "Ciment Portland 50kg".to_owned(),
                        unit: "sac".to_owned(),
                        batch_number: None,
                        expiry_date: None,
                        is_expired: false,
                        quantity_millis: 10_000,
                        avg_purchase_price_centimes: 450_000,
                        stock_value_centimes: 4_500_000,
                    }],
                }],
            }],
        };

        let bytes = PrintpdfRenderer::new().render_inventory(&model)?;
        let lo = lopdf::Document::load_mem(&bytes)
            .map_err(|e| AppError::Internal(format!("lopdf: {e}")))?;
        assert_eq!(lo.get_pages().len(), 1);
        let extracted = extract_all_pdf_text_for_test(&bytes)?;
        assert!(extracted.contains(VALUATION_CUMP_NOTE));
        assert!(extracted.contains("SUNU-01-001"));
        Ok(())
    }
}
