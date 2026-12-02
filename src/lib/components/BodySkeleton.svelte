<script lang="ts">
</script>

<div class="body-skel" role="status" aria-busy="true" aria-label="Loading message">
  <div class="para">
    <span class="skel" style:width="92%"></span>
    <span class="skel" style:width="100%"></span>
    <span class="skel" style:width="86%"></span>
    <span class="skel" style:width="58%"></span>
  </div>
  <div class="para">
    <span class="skel" style:width="96%"></span>
    <span class="skel" style:width="84%"></span>
    <span class="skel" style:width="42%"></span>
  </div>
</div>

<style>
  .body-skel {
    display: flex;
    flex-direction: column;
    gap: 20px;
    padding: 4px 0 8px;
  }
  .para {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .para .skel {
    height: 12px;
  }
</style>
