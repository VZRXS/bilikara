(() => {
  let categories = [];
  let tags = [];
  let fullFields = new Set();
  const tagKey = tag => tag.normalize("NFKC").trim().toLowerCase();

  async function load(fetchAsset) {
    const response = await fetchAsset("/catalog-categories.json");
    if (!response.ok) throw new Error("catalog-categories.json");
    const definitions = await response.json();
    categories = definitions.categories;
    tags = definitions.gatcha_tags;
    fullFields = new Set(definitions.full_field_tags.map(tagKey));
  }

  function updatePoolVisibility(select, scope) {
    const dialog = select.closest('[role="dialog"]');
    for (const section of dialog.querySelectorAll("[data-gatcha-personal-pool]")) {
      section.hidden = Boolean(scope && scope !== "pool");
    }
  }

  function resetCatalogScope(select) {
    if (!select?.value || select.value === "pool") return false;
    select.value = "pool";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    return true;
  }

  function renderScope(select, value, disabled, translate) {
    if (!select) return;
    updatePoolVisibility(select, value);
    // An older or source-mode Host only supports its existing local pool.
    select.closest("label").hidden = typeof value !== "string";
    if (typeof value !== "string") {
      select.replaceChildren();
      select.disabled = true;
      return;
    }
    const option = (label, key) => new Option(label, key);
    const group = (label, options) => {
      const element = document.createElement("optgroup");
      element.label = translate(label);
      element.append(...options);
      return element;
    };
    select.replaceChildren(option(translate("gatcha.scopePool"), "pool"),
      group("gatcha.scopeCategory", categories.filter(c => c.gatcha)
        .map(c => option(translate(`search.category.${c.key}`), `category:${c.key}`))),
      group("gatcha.scopeTag", tags.map(t => option(t.tag, `tag:${t.tag}`))));
    select.value = value || "pool";
    select.disabled = disabled || !categories.length;
  }

  window.BilikaraCatalogCategories = {
    shrinkMessage(song, t) {
      switch (song.catalog_reason) {
        case "shrink_rejected": return t("gatcha.shrink_rejected");
        case "shrink_accepted_after_confirm": return t("gatcha.shrink_accepted_after_confirm");
        default: return null;
      }
    },
    load, renderScope, updatePoolVisibility, resetCatalogScope, get categories() { return categories; },
    usesFullField: tag => fullFields.has(tagKey(tag)),
  };
})();
