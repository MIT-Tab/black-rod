from django.contrib.auth.models import AbstractUser
from django.db import models


class User(AbstractUser):
    grid_incognito_key = models.CharField(max_length=32, null=True, unique=True, editable=False)
    can_view_private_videos = models.BooleanField(default=False)

    class Meta:
        permissions = (
            (
                "exclusive_pre_access",
                "Can access exclusive pre-access ELO and speaks views",
            ),
            (
                "can_view_debug_tab_cards",
                "Can view CSVs for debug",
            ),
        )
