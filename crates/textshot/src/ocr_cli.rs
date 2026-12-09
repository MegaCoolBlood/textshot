//! `textshot ocr`: recognizes the text of an image file and prints it. Also the quickest way to
//! try the OCR engines without taking a screenshot.

use anyhow::{anyhow, Context, Result};
use textshot_core::config::OcrEngineKind;

use crate::cli::OcrArgs;
use crate::paths::AppPaths;
use crate::win::wic;

pub fn run(args: &OcrArgs, paths: &AppPaths) -> Result<()> {
    let mut cfg = paths.load_config().ocr;
    if let Some(engine) = args.engine {
        cfg.engine = engine;
    }
    if args.no_enhance {
        cfg.auto_enhance = false;
    }
    if let Some(language) = &args.language {
        match cfg.engine {
            OcrEngineKind::Windows => cfg.windows_language.clone_from(language),
            OcrEngineKind::Tesseract => cfg.tesseract.language.clone_from(language),
        }
    }
    if let Some(psm) = &args.psm {
        cfg.tesseract.psm.clone_from(psm);
    }
    if let Some(oem) = &args.oem {
        cfg.tesseract.oem.clone_from(oem);
    }

    if args.list_languages {
        return list_languages(&cfg);
    }

    let file = args
        .file
        .as_ref()
        .ok_or_else(|| anyhow!("no image file given"))?;
    wic::init_com();
    let image = wic::decode_file(file)?;
    let ocr_image = textshot_ocr::OcrImage::new(image.width, image.height, image.bgra)
        .context("the image is empty")?;
    let text = textshot_ocr::recognize(&cfg, None, &ocr_image)?;
    println!("{text}");
    Ok(())
}

fn list_languages(cfg: &textshot_core::config::OcrConfig) -> Result<()> {
    match cfg.engine {
        OcrEngineKind::Windows => {
            for language in textshot_ocr::list_windows_languages()? {
                println!("{}\t{}", language.tag, language.display_name);
            }
        }
        OcrEngineKind::Tesseract => {
            for language in textshot_ocr::list_tesseract_languages(&cfg.tesseract_path)? {
                println!("{language}");
            }
        }
    }
    Ok(())
}
