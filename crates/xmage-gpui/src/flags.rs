//! User flags, as offered by the Java client's `CountryComboBox`
//! (Mage.Client resources `/flags/<code>.png`). `(code, name)`.

pub const FLAGS: &[(&str, &str)] = &[
    ("world", "World"),("af","Afghanistan"),("ax","Åland Islands"),("al","Albania"),("dz","Algeria"),("as","American Samoa"),("ad","Andorra"),("ao","Angola"),("ai","Anguilla"),("aq","Antarctica"),("ag","Antigua and Barbuda"),("ar","Argentina"),("am","Armenia"),("aw","Aruba"),("au","Australia"),("at","Austria"),("az","Azerbaijan"),("bs","Bahamas"),("bh","Bahrain"),("bd","Bangladesh"),("bb","Barbados"),("bq","Basque"),("by","Belarus"),("be","Belgium"),("bz","Belize"),("bj","Benin"),("bm","Bermuda"),("bt","Bhutan"),("bo","Bolivia, Plurinational State of"),("ba","Bosnia and Herzegovina"),("bw","Botswana"),("bv","Bouvet Island"),("br","Brazil"),("io","British Indian Ocean Territory"),("bn","Brunei Darussalam"),("bg","Bulgaria"),("bf","Burkina Faso"),("bi","Burundi"),("cv","Cabo Verde"),("kh","Cambodia"),("cm","Cameroon"),("ca","Canada"),("catalonia","Catalonia"),("ky","Cayman Islands"),("cf","Central African Republic"),("td","Chad"),("cl","Chile"),("cn","China"),("cx","Christmas Island"),("cc","Cocos (Keeling) Islands"),("co","Colombia"),("km","Comoros"),("cg","Congo"),("cd","Congo, the Democratic Republic of the"),("ck","Cook Islands"),("cr","Costa Rica"),("ci","Côte d'Ivoire"),("hr","Croatia"),("cu","Cuba"),("cy","Cyprus"),("cz","Czechia"),("dk","Denmark"),("dj","Djibouti"),("dm","Dominica"),("do","Dominican Republic"),("ec","Ecuador"),("eg","Egypt"),("sv","El Salvador"),("england","England"),("gq","Equatorial Guinea"),("er","Eritrea"),("ee","Estonia"),("et","Ethiopia"),("europeanunion","European Union"),("fk","Falkland Islands (Malvinas)"),("fo","Faroe Islands"),("fj","Fiji"),("fi","Finland"),("fr","France"),("gf","French Guiana"),("pf","French Polynesia"),("tf","French Southern Territories"),("ga","Gabon"),("gm","Gambia"),("ge","Georgia"),("de","Germany"),("gh","Ghana"),("gi","Gibraltar"),("gr","Greece"),("gl","Greenland"),("gd","Grenada"),("gp","Guadeloupe"),("gu","Guam"),("gt","Guatemala"),("gn","Guinea"),("gw","Guinea-Bissau"),("gy","Guyana"),("ht","Haiti"),("hm","Heard Island and McDonald Islands"),("va","Holy See"),("hn","Honduras"),("hk","Hong Kong"),("hu","Hungary"),("is","Iceland"),("in","India"),("id","Indonesia"),("ir","Iran, Islamic Republic of"),("iq","Iraq"),("ie","Ireland"),("il","Israel"),("it","Italy"),("jm","Jamaica"),("jp","Japan"),("jo","Jordan"),("kz","Kazakhstan"),("ke","Kenya"),("ki","Kiribati"),("kp","Korea, Democratic People's Republic of"),("kr","Korea, Republic of"),("kw","Kuwait"),("kg","Kyrgyzstan"),("la","Lao People's Democratic Republic"),("lv","Latvia"),("lb","Lebanon"),("ls","Lesotho"),("lr","Liberia"),("ly","Libya"),("li","Liechtenstein"),("lt","Lithuania"),("lu","Luxembourg"),("mo","Macao"),("mk","Macedonia, the former Yugoslav Republic of"),("mg","Madagascar"),("mw","Malawi"),("my","Malaysia"),("mv","Maldives"),("ml","Mali"),("mt","Malta"),("mh","Marshall Islands"),("mq","Martinique"),("mr","Mauritania"),("mu","Mauritius"),("yt","Mayotte"),("mx","Mexico"),("fm","Micronesia, Federated States of"),("md","Moldova, Republic of"),("mc","Monaco"),("mn","Mongolia"),("me","Montenegro"),("ms","Montserrat"),("ma","Morocco"),("mz","Mozambique"),("mm","Myanmar"),("na","Namibia"),("nr","Nauru"),("np","Nepal"),("nl","Netherlands"),("nc","New Caledonia"),("nz","New Zealand"),("ni","Nicaragua"),("ne","Niger"),("ng","Nigeria"),("nu","Niue"),("nf","Norfolk Island"),("mp","Northern Mariana Islands"),("no","Norway"),("om","Oman"),("pk","Pakistan"),("pw","Palau"),("ps","Palestine, State of"),("pa","Panama"),("pg","Papua New Guinea"),("py","Paraguay"),("pe","Peru"),("ph","Philippines"),("pn","Pitcairn"),("pl","Poland"),("pt","Portugal"),("pr","Puerto Rico"),("qa","Qatar"),("re","Reunion"),("ro","Romania"),("ru","Russian Federation"),("rw","Rwanda"),("sh","Saint Helena, Ascension and Tristan da Cunha"),("kn","Saint Kitts and Nevis"),("lc","Saint Lucia"),("pm","Saint Pierre and Miquelon"),("vc","Saint Vincent and the Grenadines"),("ws","Samoa"),("sm","San Marino"),("st","Sao Tome and Principe"),("sa","Saudi Arabia"),("scotland","Scotland"),("sn","Senegal"),("rs","Serbia"),("sc","Seychelles"),("sl","Sierra Leone"),("sg","Singapore"),("sk","Slovakia"),("si","Slovenia"),("sb","Solomon Islands"),("so","Somalia"),("za","South Africa"),("gs","South Georgia and the South Sandwich Islands"),("es","Spain"),("lk","Sri Lanka"),("sd","Sudan"),("sr","Suriname"),("sj","Svalbard and Jan Mayen"),("sz","Swaziland"),("se","Sweden"),("ch","Switzerland"),("sy","Syrian Arab Republic"),("tw","Taiwan"),("tj","Tajikistan"),("tz","Tanzania, United Republic of"),("th","Thailand"),("tl","Timor-Leste"),("tg","Togo"),("tk","Tokelau"),("to","Tonga"),("tt","Trinidad and Tobago"),("tn","Tunisia"),("tr","Turkey"),("tm","Turkmenistan"),("tc","Turks and Caicos Islands"),("tv","Tuvalu"),("ug","Uganda"),("ua","Ukraine"),("ae","United Arab Emirates"),("gb","United Kingdom of Great Britain and Northern Ireland"),("um","United States Minor Outlying Islands"),("us","United States of America"),("uy","Uruguay"),("uz","Uzbekistan"),("vu","Vanuatu"),("ve","Venezuela, Bolivarian Republic of"),("vn","Viet Nam"),("vg","Virgin Islands, British"),("vi","Virgin Islands, U.S."),("wales","Wales"),("wf","Wallis and Futuna"),("eh","Western Sahara"),("ye","Yemen"),("zm","Zambia"),("zw","Zimbabwe"),("agender","Agender"),("aro","Aromantic"),("asexual","Asexual"),("bisexual","Bisexual"),("catgender","Catgender"),("demi","Demisexual"),("gay","Gay"),("genderfluid","Genderfluid"),("genderqueer","Genderqueer"),("intersex","Intersex"),("lesbian","Lesbian"),("lgbt","LGBT"),("nb","Nonbinary"),("pan","Pansexual"),("trans","Transgender"),
];

/// Folder with the Java client's `<code>.png` flag images, if one can be found:
/// `$XMAGE_FLAGS_DIR`, a `flags` folder next to the exe, or the vendored
/// Mage.Client resources above the exe / working directory.
pub fn image_dir() -> Option<&'static std::path::Path> {
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Some(d) = std::env::var_os("XMAGE_FLAGS_DIR").map(PathBuf::from).filter(|d| d.is_dir()) {
            return Some(d);
        }
        let vendored = Path::new("vendor").join("mage").join("Mage.Client").join("src").join("main").join("resources").join("flags");
        let starts = [std::env::current_exe().ok(), std::env::current_dir().ok()];
        for start in starts.into_iter().flatten() {
            for dir in start.ancestors() {
                for cand in [dir.join("flags"), dir.join(&vendored), dir.join("rust").join(&vendored)] {
                    if cand.join("world.png").is_file() {
                        return Some(cand);
                    }
                }
            }
        }
        None
    })
    .as_deref()
}

/// The image path for `code`, if the folder was found (no per-call disk check).
pub fn image(code: &str) -> Option<std::path::PathBuf> {
    Some(image_dir()?.join(format!("{code}.png")))
}

/// Display name of a flag code, or the code itself if unknown.
pub fn name(code: &str) -> &str {
    FLAGS.iter().find(|(c, _)| *c == code).map(|(_, n)| *n).unwrap_or(code)
}

/// Case-insensitive search on code or name; an empty query returns everything.
pub fn search(query: &str) -> Vec<(&'static str, &'static str)> {
    let q = query.trim().to_lowercase();
    FLAGS.iter().copied().filter(|(c, n)| q.is_empty() || c.to_lowercase() == q || n.to_lowercase().contains(&q)).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn search_finds_codes_and_names() {
        assert_eq!(super::name("nz"), "New Zealand");
        assert!(super::search("zeal").iter().any(|(c, _)| *c == "nz"));
        assert!(super::search("de").iter().any(|(c, _)| *c == "de"));
        assert_eq!(super::search("").len(), super::FLAGS.len());
    }
}
