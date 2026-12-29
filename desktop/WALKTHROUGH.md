# Try the 108-model gallery

Use the demo window showing **Travel** and **108 saved models**. The weights are synthetic. All three vaults share your Mac’s disk. Use only demo folders for this walkthrough.

## 1. Change the appearance

1. Click the sun or moon in the upper right.
2. Choose **Light**, then try **Dark**. Compare the text, warnings and focus outline in each.
3. Choose **Use system setting** to follow macOS again. The selection lasts for this session.

## 2. Find a model

1. Scroll several rows down. In a wide window the search bar stays at the top.
2. Press **Command-F**. Type `chat alpine`. You should see just **alpine-chat**.
3. Try `missing-demo-name`. Click **Clear search** to bring the full library back.
4. Click **Needs attention** above the covers. Try **Name**, **Size** or **Last checked**. This menu shows the current order.

## 3. Explore the library

1. Click **Favorites**. A fresh demo shows **alpine-chat** and **cedar**. Click **Favorites** again to show everything. The star beside each model adds or removes it.
2. Open **Collections → Shortlist**. You should see **alpine-chat**, **cedar** and **dune**. Try **Favorites** to narrow that list to two. Click **Clear all**.
3. Open **alpine-code** and choose **Add to collection → New collection**. Enter a name and click **Create collection**. Click **Done** and open your list from **Collections**. You can rename or remove a list without deleting the models.
4. Clear the selection. In **Filters**, set **Backup status** to **Copy recorded elsewhere** and show results. A fresh demo shows **dune** and **estuary**. Click the × beside the filter to clear it. File check and size filters can be combined. All sample models are under 1 GB.
5. Search for **alpine-chat**. Open its cover and choose **Technical specifications**. Look for **Safetensors**, **F32**, and the element count. Expand **Files and space** for hashes and sizes. Use **Back** to return to the model or **Close** to return to the gallery.

Stars and collections stay in this local profile after restarting. Search, filters and appearance are temporary. Artwork identifies the model and says nothing about its condition.

## 4. Check files without changing them

1. Search for `cedar` and click its cover.
2. Expand **Location and IDs** to see exactly which copy is selected.
3. Click **Check files**. Expect a file match. Close the result.
4. Open the three dots beside the model. Try the arrow keys, then **Escape** to close the menu.

A file match confirms the bytes in that copy. It says nothing about whether a second disk would survive a failure.

## 5. Check two existing copies

1. Search for `dune`.
2. Click **Check both copies · Archive** below the cover.
3. Confirm **Check both copies**. Both copies should pass, with a shared-storage warning. This is expected because both vaults are on the same disk.

## 6. Make a backup

1. Search for `cedar`. Use its three dots and choose **Make a backup**. The notice above the grid always refers to the named model, even during a search.
2. Select **Archive** and click **Review copy**. Check the name, destination, space and warning.
3. Click **Cancel** to practise without writing. Repeat the steps and choose **Copy to Archive** when ready.
4. On the receipt, choose **Check both copies** and confirm the read. Close the report. The shared-storage warning should remain.

## 7. Explore the drives

1. Clear your search. Click **Drives** and open **Archive**. It starts with **dune** and **estuary**. A completed backup adds **cedar**.
2. Open **Spare** from **Drives** to see the empty library.
3. Use **Drives** again to open **Travel** before saving a new model.

## 8. Save a new folder

1. Click **Save a model**. Browse opens the bundled catalog without a network request. Type `deepseek` to filter the cards locally. Clear the field and choose **Import folder**. In the macOS picker press **Command-Shift-G**, paste the full demo path ending in `Samples/silver-pine`, press **Return** and choose **Open**.
2. Expand **Files and space**. Check the source, destination and two files.
3. Try **Edit name**. Clear the name and click **Review** to see the inline message. Enter `silver-pine` and review again.
4. Select **Save to Travel**. Wait for the receipt and click **Done**. Expect **109** models. Search for `silver-pine` to find it.

## 9. Explore repair safely

Choose **Check and repair**, search for `silver-pine` and check its files. Healthy samples need no repair. The app offers recovery choices when inspection finds damage. Leave your own files untouched.

Close the window with **Command-W** when finished. Demo data stays in a temporary directory and may be removed by macOS.
