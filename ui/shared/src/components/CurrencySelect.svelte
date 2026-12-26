<script lang="ts">
  // The picker of the main currency.
  import { currency, CURRENCY_CODES, isCurrencyCode, setMainCurrency } from "../currency.svelte";
</script>

<select
  class="currency numbers"
  aria-label="Main currency"
  title="Main currency. Prices in other currencies are converted and are approximate."
  value={currency.code}
  onchange={(event) => {
    const code = event.currentTarget.value;
    if (isCurrencyCode(code)) {
      setMainCurrency(code);
    }
  }}
>
  {#each CURRENCY_CODES as code (code)}
    <option value={code}>{code}</option>
  {/each}
</select>
