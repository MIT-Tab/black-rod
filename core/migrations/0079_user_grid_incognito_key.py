from django.db import migrations, models


class Migration(migrations.Migration):
    dependencies = [("core", "0078_immaculate_grid_clue_memberships")]

    operations = [
        migrations.AddField(
            model_name="user",
            name="grid_incognito_key",
            field=models.CharField(editable=False, max_length=32, null=True, unique=True),
        ),
    ]
